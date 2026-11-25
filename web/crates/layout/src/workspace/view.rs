//! Layout vertical-slice workspace root, Objects dock, Inspector, toolbar, and status footer.

use crate::board_inspector::{self, BoardInspectorState};
use crate::canvas_interaction::{CanvasEvent, CanvasMode};
use crate::companion_placement::companion_placement_projection;
use crate::component_dispatch;
use crate::component_inspector::layout_component_inspector_projection;
use crate::inspector::{
    self, CompanionPlacementAction, CompanionPlacementProjection, LayoutComponentInspectorAction,
    LayoutComponentInspectorLifetime,
};
use crate::inspector_types::{ComponentInspectorView, LayoutComponentInspectorOwner};
use crate::layout_key_selection_actions::SelectedKeysActions;
use crate::layout_matrix_relations::{
    MatrixRelationsPanel, PlacementBreadcrumb, matrix_context_relations, relation_target_request,
};
use crate::matrix_relations::MatrixRelations;
use crate::matrix_transform_operation::MatrixTransformFields;
use crate::objects::{
    self, LayoutAlignState, LayoutCommandPill, LayoutInspectorTab, LayoutSnapIntent,
    LayoutTransformActions, LayoutWorkspaceState, Objects, TreeContext, TreeSelectRequest,
    use_canvas_align, use_key_size,
};
use crate::outline::OutlineVersionInspector;
use crate::part_placement::PartPlacementSession;
use crate::workspace::canvas::SceneSource;
use crate::workspace::canvas_adapter::{
    CanvasAdapter, CanvasSurface, build_canvas_pointer, use_canvas_surface,
};
use crate::workspace::context_summary::{self, ContextSummary};
use crate::workspace::input::LayoutInput;
use crate::workspace::runtime_providers::{
    LayoutRuntimeBundle, LayoutRuntimeHandle, add_matrix_surface, board_visible_parts,
};
use crate::workspace::scene::{
    LayoutCanvasExtras, render_layout_canvas, selected_bridge, selection_geometry_anchor,
    split_focused_half, use_canvas_selection_state, use_outline_overlay,
};
use crate::workspace::selection_handlers::{
    SelectionKindInput, layout_owner_is_current, on_selection_kind_handler, on_snap_intent_handler,
    tree_select_to_ui, use_toolbar_selection_availability,
};
use boardstudio_application::{AcceptedSnapshot, ReadModel, Scope, SelectionMode};
use boardstudio_model::model::{ProjectDoc, Vec2};
use boardstudio_web_parts::parts::PartsQuery;
use boardstudio_web_parts::workspace::PartsWorkspaceState;
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    finding_navigation::{
        layout_finding_return_is_current, layout_findings_for_display, presented_findings,
    },
    selection::{self, SelectionAdapter},
    state::LayoutOwnerIdentity,
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_layers::{CanvasLayers, layout_groups},
    canvas_navigation::CanvasNavigationState,
    canvas_status_footer::StatusFooter,
    findings_inspector::FindingNavigator,
    keyboard::stop_space_pan,
    panels::{
        PanelMode, PanelSettings, WorkspacePanelSettings, is_compact_viewport,
        pin_inspector_on_desktop,
    },
    ui::{
        button::{Button, ButtonVariant},
        collapsible::{Collapsible, CollapsibleContent, CollapsibleTrigger},
        command::{Command, use_commands},
        icons::ChevronDown,
        tabs::{Tabs, TabsContent, TabsList, TabsTrigger},
        toggle_group::{ToggleGroup, ToggleItem},
        tooltip::{Tooltip, TooltipContent, TooltipTrigger},
    },
    workbench_actions::WorkbenchActions,
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
use dioxus::prelude::*;
use std::{
    collections::{BTreeSet, HashSet},
    rc::Rc,
};

struct LayoutView {
    board_inspector: BoardInspectorState,
    key_size: objects::KeySizeState,
    layout_align: LayoutAlignState,
    selection: crate::workspace::scene::CanvasSelectionState,
    component_inspector: Option<ComponentInspectorView>,
    companion_placement: Option<CompanionPlacementProjection>,
    board_inspector_projection: Option<board_inspector::BoardInspectorProjection>,
    show_position_inspector: bool,
    context_summary: Option<ContextSummary>,
    canvas_aria_label: &'static str,
    transform: LayoutTransformActions,
    on_view_mode: EventHandler<bool>,
    on_toggle_footprints: EventHandler<()>,
    on_selection_kind: EventHandler<objects::LayoutSelectionKind>,
    on_snap_intent: EventHandler<LayoutSnapIntent>,
    on_show_relationships: EventHandler<()>,
    on_component_inspector_action: EventHandler<LayoutComponentInspectorAction>,
    on_companion_placement_action: EventHandler<CompanionPlacementAction>,
}

#[derive(Clone)]
struct LayoutInspectorData(Rc<LayoutView>);

impl PartialEq for LayoutInspectorData {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

#[component]
pub fn LayoutWorkspace(
    #[props(default)] guide: ChromeGuideSlots,
    #[props(default)] on_browse_parts: Option<EventHandler<()>>,
    #[props(default)] parts_query: Option<PartsQuery>,
) -> Element {
    let store = use_app_store();
    let render_scope = store.scope.read().clone();
    let snapshot = store.accepted_snapshot();
    match (render_scope, snapshot) {
        (Some(render_scope), Some(snapshot)) => rsx! {
            LayoutWorkspaceBody {
                render_scope,
                snapshot,
                guide,
                on_browse_parts,
                parts_query,
            }
        },
        _ => rsx! {},
    }
}

#[component]
fn LayoutWorkspaceBody(
    render_scope: Scope,
    snapshot: AcceptedSnapshot,
    guide: ChromeGuideSlots,
    on_browse_parts: Option<EventHandler<()>>,
    parts_query: Option<PartsQuery>,
) -> Element {
    let store = use_app_store();
    let _ = store.snapshot_meta.read();
    let _ = store.document.read();
    let _ = store.scene.read();
    let _ = store.selection.read();
    let _ = store.camera.read();
    let _ = store.display_preview.read();
    let _ = store.snap_guide.read();
    let _ = store.layers.hidden.read();
    let _ = store.layers.footprints.read();
    let _ = store.panels.objects_open.read();
    let _ = store.panels.inspector_open.read();

    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let adapter = use_context::<SelectionAdapter>();
    let actions = try_use_context::<WorkbenchActions>();
    let panels = use_context::<WorkspacePanelSettings>();
    let canvas_navigation = use_context::<CanvasNavigationState>();
    let layout_state = bundle.layout_state;
    let runtime = store.runtime();

    use_drop(move || {
        layout_state.on_leave_layout();
    });

    let model = Rc::new(runtime.model());
    let resolved_document = store
        .resolved_document
        .read()
        .as_ref()
        .map(|doc| doc.0.clone());
    let document = resolved_document.unwrap_or_else(|| snapshot.document.clone());
    let scene = model
        .display_preview
        .clone()
        .unwrap_or_else(|| snapshot.scene.clone());
    let owner = LayoutOwnerIdentity {
        scope: Some(render_scope.clone()),
        token: model.accepted.as_ref().map(|s| s.token),
        revision: model.accepted.as_ref().map(|s| s.document.revision),
        workspace: Workspace::Layout,
    };

    let ctx = use_layout_view(
        store,
        &bundle,
        &adapter,
        &panels,
        &snapshot,
        &model,
        &render_scope,
        &owner,
    );

    let visible = board_visible_parts(&document, &model.active_board_id);
    let visible_ids: Vec<String> = visible.iter().map(|part| part.id.clone()).collect();
    let interaction_version = use_signal(|| 0_u64);
    let pointer = build_canvas_pointer(
        render_scope.clone(),
        owner.clone(),
        visible_ids.clone(),
        bundle.svg.clone(),
        bundle.scene_bounds.canvas_bounds(),
        bundle.tree_cell_anchor.clone(),
        bundle.matrix_transform_inspector.clone(),
    );

    let (keyboard, key_up) = build_layout_keyboard_handlers(
        bundle.input,
        bundle.mirrored_pair.clone(),
        bundle.part_placement.clone(),
        bundle.matrix_placement.clone(),
        layout_state.transform_tool(),
        layout_state.snap_settings(),
    );
    let handlers = use_canvas_surface(
        CanvasAdapter {
            surface: CanvasSurface {
                runtime: runtime.clone(),
                svg: bundle.svg.clone(),
                adapter: adapter.clone(),
                interaction: bundle.input.interaction(),
                scope: render_scope.clone(),
                owner: owner.clone(),
                workspace: store.workspace,
                bounds: bundle.scene_bounds.canvas_bounds(),
                tree_cell_anchor: bundle.tree_cell_anchor.clone(),
                layout_state,
                transform_inspector: bundle.matrix_transform_inspector.clone(),
                range_ids: Rc::new(visible_ids),
            },
            navigation: canvas_navigation,
            part_placement: bundle.part_placement.clone(),
            matrix_placement: bundle.matrix_placement.clone(),
            mirrored_pair: bundle.mirrored_pair.clone(),
            interaction_version,
        },
        bundle.svg_mount,
        keyboard,
        key_up,
    );
    let mut input = bundle.input;
    let layout_keyboard = handlers.keyboard;
    use_hook(move || {
        input.keyboard.set(Some(layout_keyboard));
    });
    use_drop(move || {
        if *input.keyboard.peek() == Some(layout_keyboard) {
            input.dispatch(CanvasEvent::ScopeChanged);
            input.keyboard.set(None);
        }
    });

    let overlay = use_outline_overlay(
        &model,
        &render_scope,
        &owner,
        &bundle.tree_cell_anchor,
        &bundle.scene_bounds,
        bundle.zoom_surface_size,
        bundle.outline_inspector.as_ref(),
    );
    let bridge = selected_bridge(&snapshot, ctx.selection.selected_tree_context.as_ref());
    let focused_half = split_focused_half(&document, layout_state.split_focus());
    let anchor = (!layout_state.assembly_3d()())
        .then(|| {
            selection_geometry_anchor(
                &visible,
                &scene,
                &model.selected_part_ids,
                bundle.svg.borrow().is_some(),
                bundle.zoom_surface_size,
                bundle.scene_bounds.width,
                bundle.scene_bounds.height,
                bundle.scene_bounds.view_x,
            )
        })
        .flatten();
    let canvas_element = render_layout_canvas(crate::workspace::scene::LayoutCanvasInputs {
        store,
        layout_state,
        scope: &render_scope,
        snapshot: &snapshot,
        model: &model,
        owner: &owner,
        camera: &bundle.scene_bounds,
        svg: &bundle.svg,
        zoom_surface_size: bundle.zoom_surface_size,
        handlers: &handlers,
        pointer: &pointer,
        matrix_transform_inspector: &bundle.matrix_transform_inspector,
        matrix_placement: &bundle.matrix_placement,
        mirrored_pair: &bundle.mirrored_pair,
        part_placement: &bundle.part_placement,
        outline_inspector: bundle.outline_inspector.as_ref(),
        overlay: &overlay,
        selection: &ctx.selection,
        transform_actions: &ctx.transform,
        canvas_aria_label: ctx.canvas_aria_label,
        extras: LayoutCanvasExtras {
            bridge,
            focused_half,
            anchor,
        },
    });
    let pills = canvas_status_pills(
        &document,
        &bundle.part_placement,
        &ctx.selection,
        layout_state,
    );
    let commands = use_view_commands(
        ctx.on_view_mode,
        ctx.on_toggle_footprints,
        layout_state,
        store.panels.objects_open,
        store.panels.inspector_open,
        panels.objects,
    );
    use_commands(commands);

    let toolbar = layout_toolbar(&owner, &bundle, &ctx, layout_state, store);
    let assembly_3d = layout_state.assembly_3d()();
    let on_snap_intent = ctx.on_snap_intent;
    let inspector_data = LayoutInspectorData(Rc::new(ctx));

    let browse = on_browse_parts.or_else(|| actions.map(|a| a.browse_parts));
    let parts_state = try_use_context::<PartsWorkspaceState>();
    let fallback_query = use_signal(String::new);
    let resolved_query = parts_query
        .or_else(|| parts_state.map(PartsWorkspaceState::query))
        .unwrap_or(fallback_query);

    let objects = rsx! {
        LayoutObjects {
            on_browse_parts: browse,
            parts_query: Some(resolved_query),
        }
    };
    let inspector = rsx! { LayoutInspector { data: inspector_data } };
    let objects_header_action = add_object_header_action(layout_state.add_object_menu_open());
    let layers = (!assembly_3d).then(canvas_layers);
    let objects_footer = (!assembly_3d).then(|| snap_dock(layout_state, on_snap_intent));
    let canvas_overlay = add_matrix_surface(
        bundle.matrix_setup.clone(),
        bundle.mirrored_pair.clone(),
        guide.active,
    );

    let active_part_position = model.selected_part_ids.first().and_then(|selected_id| {
        visible
            .iter()
            .find(|part| part.id == *selected_id)
            .map(|part| {
                scene
                    .transforms
                    .iter()
                    .find(|transform| transform.id == part.id)
                    .map(|transform| transform.pose.at)
                    .unwrap_or(part.pose.at)
            })
    });
    let findings = layout_findings_for_display(
        &snapshot.scene.findings,
        model
            .display_preview
            .as_ref()
            .map(|preview| preview.findings.as_slice()),
    );
    let status_footer = StatusFooter {
        count: presented_findings(&findings, &document).len(),
        part_position: active_part_position,
    };
    let status = if assembly_3d {
        status_footer.summary(model.camera.zoom)
    } else {
        status_footer.controls(
            bundle.footer_selection_available,
            bundle.scene_bounds.zoom_percent,
            &model,
            bundle.camera_actions,
        )
    };

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Layout,
            objects: Some(objects),
            objects_header_action: Some(objects_header_action),
            objects_footer,
            layers,
            inspector: Some(inspector),
            toolbar: Some(toolbar),
            canvas: rsx! {
                {canvas_element}
                {pills}
            },
            canvas_overlay: Some(canvas_overlay),
            status: Some(status),
            guide,
        }
    }
}

#[component]
fn LayoutObjects(
    on_browse_parts: Option<EventHandler<()>>,
    parts_query: Option<PartsQuery>,
) -> Element {
    let adapter = use_context::<SelectionAdapter>();
    let actions = try_use_context::<WorkbenchActions>();
    let layout_state = use_context::<LayoutWorkspaceState>();
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let on_select = use_callback(move |req: TreeSelectRequest| {
        if let Some(a) = actions {
            a.select_tree.call(tree_select_to_ui(req));
        }
    });
    let on_navigate = actions.map(|a| a.navigate).unwrap_or_default();
    let on_nudge = actions.map(|a| a.nudge_tree).unwrap_or_default();
    rsx! {
        div { class: "block h-auto overflow-visible",
            Objects {
                selected_context: adapter.selected_context,
                on_select,
                on_navigate,
                on_nudge,
                matrix_setup: Some(bundle.matrix_setup.clone()),
                matrix_inspector: Some(bundle.matrix_inspector.clone()),
                pair_created: Some(bundle.pair_created_selection),
                on_place_component: Some(bundle.part_placement.on_place_component),
                layout_target: Some(bundle.layout_target),
                parts_query,
                on_browse_parts,
                placement_error: bundle.placement_error(),
                add_object_menu_open: Some(layout_state.add_object_menu_open()),
            }
        }
    }
}

fn add_object_header_action(mut menu_open: Signal<bool>) -> Element {
    let open = menu_open();
    rsx! {
        div { class: "relative flex-none border-b border-border px-2.5 py-2 [&>button]:min-h-[38px] [&>button]:w-full",
            Button {
                variant: ButtonVariant::Secondary,
                button_type: "button",
                id: "m1-add-object-trigger",
                aria_label: "Add object",
                class: "max-[760px]:min-h-control-touch!",
                onkeydown: stop_space_pan,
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

fn layout_toolbar(
    owner: &LayoutOwnerIdentity,
    bundle: &LayoutRuntimeBundle,
    ctx: &LayoutView,
    layout_state: LayoutWorkspaceState,
    store: AppStore,
) -> Element {
    let assembly_3d = layout_state.assembly_3d()();
    let footprints_pressed =
        (store.layers.footprints)() && !(store.layers.hidden)().contains("Footprints");
    let on_view_mode = ctx.on_view_mode;
    let on_toggle_footprints = ctx.on_toggle_footprints;
    let has_selection_context =
        bundle.matrix_transform_inspector.is_active() || ctx.component_inspector.is_some();
    rsx! {
        div {
            class: "pointer-events-none absolute inset-0 z-[12] [container:layout-toolbar/inline-size] [&>*]:pointer-events-auto",
            "data-workspace-toolbar": "layout",
            onkeydown: stop_space_pan,
            div { class: "pointer-events-none! absolute inset-x-3 top-3 max-[760px]:inset-x-2 max-[760px]:top-2",
                if !assembly_3d {
                    LayoutCommandPill {
                        command_label: "Layout commands".to_owned(),
                        menu_owner_key: format!("{owner:?}"),
                        open_menu: layout_state.command_menu(),
                        transform: ctx.transform.clone(),
                        align: ctx.layout_align.clone(),
                        selection_kind: layout_state.selection_kind()(),
                        snap_settings: layout_state.snap_settings(),
                        on_selection_kind: ctx.on_selection_kind,
                        on_snap_intent: ctx.on_snap_intent,
                        has_selection_context,
                        show_relationships: true,
                        on_show_relationships: ctx.on_show_relationships,
                        snap_in_dock: true,
                    }
                }
            }
            div { class: "absolute bottom-2 left-3 z-[11] flex gap-0.5 rounded-[8px] bg-toolbar p-[3px]",
                ToggleGroup {
                    aria_label: "Design view",
                    horizontal: true,
                    pressed: Some(HashSet::from([if assembly_3d { 1usize } else { 0usize }])),
                    on_pressed_change: move |next: HashSet<usize>| {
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
                                        rect { x: "3", y: "3", width: "14", height: "14", rx: "2" }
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
                        pressed: Some(if footprints_pressed { HashSet::from([0usize]) } else { HashSet::new() }),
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
                                            rect { x: "5", y: "4", width: "10", height: "12", rx: "1" }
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
fn LayoutInspector(data: LayoutInspectorData) -> Element {
    let store = use_app_store();
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let actions = try_use_context::<WorkbenchActions>();
    let ctx = &data.0;
    let layout_state = bundle.layout_state;
    let interaction = bundle.input.interaction();
    let mut key_size_open = use_signal(|| true);
    let matrix_relationship_escape_target = use_signal(|| None::<TreeSelectRequest>);
    let component_owner = ctx
        .component_inspector
        .as_ref()
        .map(|view| view.owner.clone());
    let board_inspector_visible = ctx.board_inspector_projection.is_some();
    let observed_relationship_target = matrix_relationship_escape_target().filter(|target_value| {
        !board_inspector_visible
            && component_owner.as_ref().is_none_or(|owner| {
                matrix_relationship_escape_target_is_current(target_value, owner)
            })
    });

    let findings_nav = try_use_context::<FindingNavigator>();
    let runtime = store.runtime();
    let model = runtime.model();
    let current_scope = runtime.scope();
    let owner = LayoutOwnerIdentity {
        scope: current_scope,
        token: model.accepted.as_ref().map(|s| s.token),
        revision: model.accepted.as_ref().map(|s| s.document.revision),
        workspace: Workspace::Layout,
    };
    let selected_tree_context = &ctx.selection.selected_tree_context;
    let relation_scope = selected_tree_context
        .as_ref()
        .map(|selected| selected.scope.clone());
    let on_select_context = actions.map(|a| a.select_tree).unwrap_or_default();
    let mut inspector_tab = layout_state.inspector_tab();
    let mut return_target = matrix_relationship_escape_target;
    let on_matrix_relationship_escape = use_callback(move |request: TreeSelectRequest| {
        return_target.set(None);
        inspector_tab.set(LayoutInspectorTab::Properties);
        on_select_context.call(tree_select_to_ui(request));
    });
    let on_navigate_relation = {
        let runtime = runtime.clone();
        let relation_scope = relation_scope.clone();
        let mut relation_escape_target = matrix_relationship_escape_target;
        let mut relation_tab = layout_state.inspector_tab();
        use_callback(move |context: TreeContext| {
            let Some(scope) = relation_scope.clone() else {
                return;
            };
            let request = TreeSelectRequest {
                scope,
                context,
                mode: SelectionMode::Replace,
                outline_action: None,
            };
            let Some(request) = relation_target_request(&runtime, request) else {
                return;
            };
            if matches!(request.context, TreeContext::Component { .. }) {
                relation_escape_target.set(Some(request.clone()));
                relation_tab.set(LayoutInspectorTab::Properties);
            }
            on_select_context.call(tree_select_to_ui(request));
        })
    };
    let on_open_relation_context = {
        let runtime = runtime.clone();
        let relation_scope = relation_scope.clone();
        use_callback(move |context: TreeContext| {
            let Some(scope) = relation_scope.clone() else {
                return;
            };
            let request = TreeSelectRequest {
                scope,
                context,
                mode: SelectionMode::Replace,
                outline_action: None,
            };
            let Some(request) = relation_target_request(&runtime, request) else {
                return;
            };
            on_select_context.call(tree_select_to_ui(request));
        })
    };
    let matrix_transform_inspector = &bundle.matrix_transform_inspector;
    let on_pick_splay_origin = {
        let mut pending = layout_state.pending_splay_origin_pick();
        let controller = matrix_transform_inspector.clone();
        use_callback(move |()| {
            let Some(projection) = controller.projection() else {
                return;
            };
            if matches!(&projection.owner.context, TreeContext::Column { .. })
                && controller.editable()
                && interaction.switch_pick(CanvasMode::PickingSplayOrigin)
            {
                pending.set(Some(projection.owner));
                interaction.on_cancel(move || {
                    let mut pending = pending;
                    pending.set(None);
                });
            }
        })
    };
    let on_pick_anchor = {
        let mut pending = layout_state.pending_anchor_pick();
        let controller = matrix_transform_inspector.clone();
        use_callback(move |()| {
            let Some(projection) = controller.projection() else {
                return;
            };
            if matches!(&projection.owner.context, TreeContext::Matrix { .. })
                && controller.editable()
                && interaction.switch_pick(CanvasMode::PickingMatrixAnchor)
            {
                controller.clear_aggregate_pick();
                pending.set(Some(projection.owner));
                let controller = controller.clone();
                interaction.on_cancel(move || {
                    let mut pending = pending;
                    controller.clear_aggregate_pick();
                    pending.set(None);
                });
            }
        })
    };
    let anchor_pick_pending = layout_state.pending_anchor_pick()().is_some();
    let on_cancel_anchor_pick = {
        let mut pending = layout_state.pending_anchor_pick();
        let controller = matrix_transform_inspector.clone();
        use_callback(move |()| {
            interaction.end(CanvasMode::PickingMatrixAnchor);
            controller.clear_aggregate_pick();
            pending.set(None);
        })
    };
    let matrix_relations: Option<MatrixRelations> =
        matrix_context_relations(&model, selected_tree_context.as_ref());
    let findings_return_available = findings_nav.as_ref().is_some_and(|nav| {
        nav.return_target()().as_ref().is_some_and(|target| {
            layout_finding_return_is_current(&model, &owner, selected_tree_context.as_ref(), target)
        })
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
    let board_context_header = ctx.board_inspector_projection.is_some();
    let show_context_header =
        bundle.outline_inspector.is_none() && ctx.component_inspector.is_none();
    let matrix_context_tabs = ctx.component_inspector.is_none()
        && bundle.outline_inspector.is_none()
        && ctx.board_inspector_projection.is_none()
        && matrix_transform_inspector.is_active();
    let properties = rsx! {
        if bundle.outline_inspector.is_none() {
            if let Some(view) = ctx.component_inspector.clone() {
                inspector::LayoutComponentInspector {
                    view,
                    on_action: ctx.on_component_inspector_action,
                }
            } else if ctx.show_position_inspector {
                boardstudio_web_ui_shared::position_inspector::PositionInspector {}
            }
        }
        if let Some(projection) = ctx.companion_placement.clone() {
            inspector::CompanionPlacementInspector {
                projection,
                on_apply: ctx.on_companion_placement_action,
            }
        }
        if bundle.matrix_inspector.is_active() {
            objects::MatrixInspector { matrix: bundle.matrix_inspector.clone() }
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
                    objects::KeySizeControls { state: ctx.key_size.clone() }
                }
            }
        }
        if matrix_transform_inspector.is_active() {
            objects::MatrixTransformInspector {
                controller: matrix_transform_inspector.clone(),
                on_pick_splay_origin,
                on_pick_anchor,
                anchor_pick_pending,
                on_cancel_anchor_pick,
                on_navigate_anchor_part: on_open_relation_context,
            }
        }
        if let Some(outline) = bundle.outline_inspector.clone() {
            OutlineVersionInspector { outline }
        }
        if ctx.board_inspector_projection.is_some() {
            board_inspector::BoardInspector { state: ctx.board_inspector.clone() }
        }
    };
    let mut tab = layout_state.inspector_tab();
    rsx! {
        SelectedKeysActions {}
        MatrixRelationshipEscape {
            target: observed_relationship_target,
            component_owner,
            on_escape: on_matrix_relationship_escape,
        }
        if findings_return_available {
            if let Some(findings_nav) = findings_nav.clone() {
                div { class: "flex items-center gap-2 text-sm text-muted-foreground",
                    onkeydown: stop_space_pan,
                    Button {
                        variant: ButtonVariant::Secondary,
                        class: "max-[760px]:min-h-control-touch",
                        id: "m1-layout-findings-back-to-selection",
                        button_type: "button",
                        onclick: move |_| findings_nav.return_from_layout_finding(),
                        "Back to selection"
                    }
                }
            }
        }
        if show_context_header {
            if let Some(title) = context_title.as_ref() {
                section {
                    class: if board_context_header {
                        "border-b border-border bg-card px-4 pt-6 pb-4 [&_h2]:m-0 [&_h2]:text-2xl [&_h2]:leading-tight [&_p]:mt-1.5 [&_p]:text-muted-foreground"
                    } else {
                        "border-b border-border bg-card px-4 pt-6 pb-4 [&_h2]:m-0 [&_h2]:text-xl [&_h2]:leading-tight [&_p]:mt-1.5 [&_p]:text-muted-foreground"
                    },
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
                PlacementBreadcrumb {
                    relations,
                    on_navigate: on_navigate_relation,
                    on_open_owner: on_open_relation_context,
                }
            }
            Tabs { horizontal: true,
                attributes: vec![dioxus::events::onkeydown(stop_space_pan)],
                value: Some(if tab() == LayoutInspectorTab::Properties {
                    "properties".to_owned()
                } else {
                    "relations".to_owned()
                }),
                on_value_change: move |value: String| {
                    tab.set(if value == "relations" {
                        LayoutInspectorTab::Relations
                    } else {
                        LayoutInspectorTab::Properties
                    })
                },
                TabsList {
                    aria_label: "Inspector details",
                    class: "layout-inspector-tabs",
                    TabsTrigger { index: 0usize, value: "properties", "Properties" }
                    TabsTrigger { index: 1usize, value: "relations", "Relations" }
                }
                TabsContent { index: 0usize, value: "properties", {properties.clone()} }
                TabsContent { index: 1usize, value: "relations",
                    MatrixRelationsPanel {
                        relations: matrix_relations,
                        controller: matrix_transform_inspector.clone(),
                        on_navigate: on_navigate_relation,
                        on_open_owner: on_open_relation_context,
                    }
                }
            }
        } else {
            {properties}
        }
    }
}

#[component]
fn ActiveRelationEscape(escape: EventHandler<()>) -> Element {
    let mut input = use_context::<LayoutInput>();
    use_hook(move || {
        input.relation_escape.set(Some(escape));
    });
    use_drop(move || {
        if *input.relation_escape.peek() == Some(escape) {
            input.relation_escape.set(None);
        }
    });
    rsx! {}
}

#[component]
pub fn MatrixRelationshipEscape(
    target: Option<TreeSelectRequest>,
    component_owner: Option<LayoutComponentInspectorOwner>,
    on_escape: EventHandler<TreeSelectRequest>,
) -> Element {
    let request = target
        .as_ref()
        .filter(|target| {
            component_owner
                .as_ref()
                .is_some_and(|owner| matrix_relationship_escape_target_is_current(target, owner))
        })
        .map(|target| TreeSelectRequest {
            scope: target.scope.clone(),
            context: TreeContext::Board {
                board_id: target.scope.board_id.clone(),
            },
            mode: target.mode,
            outline_action: None,
        });
    let escape_request = request.clone();
    let escape = use_callback(move |()| {
        if let Some(request) = escape_request.clone() {
            on_escape.call(request);
        }
    });
    rsx! {
        if request.is_some() {
            ActiveRelationEscape { escape }
        }
    }
}

fn matrix_relationship_escape_target_is_current(
    target: &TreeSelectRequest,
    component_owner: &LayoutComponentInspectorOwner,
) -> bool {
    target.scope == component_owner.scope
        && matches!(
            &target.context,
            TreeContext::Component {
                part_id: Some(part_id),
                ..
            } if part_id == &component_owner.part_id
        )
}

#[allow(clippy::too_many_arguments)]
fn use_layout_view(
    store: AppStore,
    bundle: &LayoutRuntimeBundle,
    adapter: &SelectionAdapter,
    panels: &WorkspacePanelSettings,
    snapshot: &AcceptedSnapshot,
    model: &Rc<ReadModel>,
    scope: &Scope,
    owner: &LayoutOwnerIdentity,
) -> LayoutView {
    let layout_state = bundle.layout_state;
    let runtime = store.runtime();
    let workspace = store.workspace;

    let board_inspector =
        board_inspector::use_board_inspector(runtime.clone(), adapter.selected_context, workspace);
    let key_size = use_key_size(runtime.clone(), adapter.selected_context, workspace);
    let layout_align = use_canvas_align(
        runtime.clone(),
        adapter.selected_context,
        workspace,
        Workspace::Layout,
    );
    let lifetime = use_hook(|| Rc::new(LayoutComponentInspectorLifetime::default()));
    let selection_state = use_canvas_selection_state(
        store,
        snapshot,
        model,
        &snapshot.document,
        scope,
        owner,
        &bundle.scene_bounds,
    );

    let selected_tree_context = &selection_state.selected_tree_context;
    let component_inspector_key = component_dispatch::layout_component_inspector_owner_key(
        model,
        Workspace::Layout,
        selected_tree_context.as_ref(),
    );
    let component_inspector_generation = lifetime.update(component_inspector_key);
    let component_inspector_identity = (
        owner.token,
        owner.scope.clone(),
        model.active_board_id.clone(),
        model.active_instance_id.clone(),
        model.selected_part_ids.clone(),
        selected_tree_context.clone(),
        component_inspector_generation,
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
                ws,
            ) = identity;
            if ws != Workspace::Layout {
                return None;
            }
            let model = runtime.model();
            if model.accepted.as_ref().map(|s| s.token) != token
                || model.active_board_id != active_board_id
                || model.active_instance_id != active_instance_id
                || model.selected_part_ids != selected_part_ids
            {
                return None;
            }
            layout_component_inspector_projection(&model, selected.as_ref(), context_generation)
        }
    }))
    .read()
    .clone();
    let companion_placement =
        companion_placement_projection(model, selected_tree_context.as_ref(), scope.scope_epoch);
    let board_inspector_projection = board_inspector.projection.clone().filter(|_| {
        component_inspector.is_none()
            && !bundle.matrix_inspector.is_active()
            && key_size.projection.is_none()
            && !bundle.matrix_transform_inspector.is_active()
            && bundle.outline_inspector.is_none()
    });
    let show_position_inspector = board_inspector_projection.is_none()
        && component_inspector.is_none()
        && selected_tree_context.as_ref().is_none_or(|selected| {
            boardstudio_web_ui_model::tree::selection_is_single_component(model, &selected.context)
        });
    let context_summary = selected_tree_context
        .as_ref()
        .and_then(|selected| context_summary::summarize(model, &selected.context));
    let canvas_aria_label = if bundle.matrix_placement.placement.is_some()
        || bundle.matrix_placement.busy
    {
        "Matrix placement canvas. Move the pointer or use arrow keys; click or press Enter to place, Escape to cancel."
    } else {
        "Keyboard layout; drag components, hold Shift for range selection, hold Space and drag to pan, or use position controls"
    };

    let layout_assembly_3d = layout_state.assembly_3d();
    let layout_snap_settings = layout_state.snap_settings();
    let layout_selection_kind = layout_state.selection_kind();
    let layout_transform_tool = layout_state.transform_tool();
    let objects_open = store.panels.objects_open;
    let inspect_open = store.panels.inspector_open;
    let on_selection_kind = on_selection_kind_handler(
        SelectionKindInput {
            runtime: runtime.clone(),
            adapter: adapter.clone(),
            owner: owner.clone(),
            tree_cell_anchor: bundle.tree_cell_anchor.clone(),
            objects_open,
            inspect_open,
            selection_kind: layout_selection_kind,
            workspace,
            inspector_panel_settings: panels.inspector,
        },
        Workspace::Layout,
    );
    let on_snap_intent = on_snap_intent_handler(
        runtime.clone(),
        owner.clone(),
        layout_snap_settings,
        workspace,
        Workspace::Layout,
    );
    let mut footprints = store.layers.footprints;
    let on_toggle_footprints = use_callback(move |()| footprints.set(!footprints()));
    let on_show_relationships = {
        let mut inspect_open = inspect_open;
        use_callback(move |()| inspect_open.set(true))
    };
    let on_view_mode = {
        let runtime = runtime.clone();
        let owner = owner.clone();
        let matrix_setup = bundle.matrix_setup.clone();
        let input = bundle.input;
        use_callback(move |assembly_3d| {
            if !layout_owner_is_current(&runtime, workspace, &owner) {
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
    let accepted_source = SceneSource {
        document: snapshot.document.clone(),
        scene: bundle.scene_bounds.accepted_canvas_source.scene.clone(),
        board_id: bundle.scene_bounds.accepted_canvas_source.board_id.clone(),
    };
    let toolbar_selection_availability = use_toolbar_selection_availability(
        bundle.tree_cell_anchor.clone(),
        owner.clone(),
        accepted_source,
        snapshot,
        model,
        selected_tree_context.clone(),
        Some(Workspace::Layout),
    );
    let board = snapshot
        .document
        .boards
        .iter()
        .find(|board| board.id == model.active_board_id);
    let board_part_ids: HashSet<_> = board
        .into_iter()
        .flat_map(|board| board.part_ids.iter().map(String::as_str))
        .collect();
    let matrices = boardstudio_web_ui_model::tree::visible_matrices(
        &snapshot.document,
        &model.active_board_id,
        &board_part_ids,
    );
    let properties_available = selected_tree_context.as_ref().is_some_and(|selected| {
        matches!(
            &selected.context,
            TreeContext::Matrix { .. }
                | TreeContext::Row { .. }
                | TreeContext::Column { .. }
                | TreeContext::Key { .. }
                | TreeContext::Component { .. }
        )
    }) && (show_position_inspector
        || bundle.matrix_transform_inspector.is_active());
    let on_show_properties = {
        let runtime = runtime.clone();
        let owner = owner.clone();
        let inspector_panel_settings = panels.inspector;
        let mut objects_open = objects_open;
        let mut inspect_open = inspect_open;
        use_callback(move |()| {
            if !layout_owner_is_current(&runtime, workspace, &owner) {
                return;
            }
            pin_inspector_on_desktop(inspector_panel_settings);
            objects_open.set(false);
            inspect_open.set(true);
        })
    };
    let matrix_ids: BTreeSet<_> = matrices.iter().map(|matrix| matrix.id.clone()).collect();
    let on_transform_tool = {
        let runtime = runtime.clone();
        let adapter = adapter.clone();
        let mut active_tool = layout_transform_tool;
        let owner = owner.clone();
        use_callback(move |tool| {
            if !layout_owner_is_current(&runtime, workspace, &owner) {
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
                TreeContext::Matrix { matrix_id }
                | TreeContext::Row { matrix_id, .. }
                | TreeContext::Column { matrix_id, .. }
                | TreeContext::Key { matrix_id, .. } => matrix_id.as_str(),
                TreeContext::Component {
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
        bundle
            .matrix_transform_inspector
            .projection()
            .and_then(|projection| match projection.fields {
                MatrixTransformFields::Matrix {
                    rotation_followed, ..
                } => Some(rotation_followed),
                _ => None,
            });
    let transform = LayoutTransformActions {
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
        use_callback(move |action: LayoutComponentInspectorAction| {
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
        let adapter = adapter.clone();
        use_callback(move |action: CompanionPlacementAction| {
            component_dispatch::dispatch_companion_placement_action(
                &runtime,
                workspace,
                &adapter,
                companion_placement_error,
                action,
            );
        })
    };

    LayoutView {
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
        on_show_relationships,
        on_component_inspector_action,
        on_companion_placement_action,
    }
}

fn build_layout_keyboard_handlers(
    input: LayoutInput,
    mirrored_pair: objects::MirroredPairSession,
    placement: PartPlacementSession,
    matrix_placement: objects::MatrixPlacementSession,
    mut transform_tool: Signal<Option<objects::LayoutTransformTool>>,
    snap_settings: Signal<objects::LayoutSnapSettings>,
) -> (
    impl FnMut(KeyboardEvent) + Clone + 'static,
    impl FnMut(KeyboardEvent) + Clone + 'static,
) {
    let interaction = input.interaction();
    let keyboard = move |event: KeyboardEvent| {
        let key = event.key();
        let delta = match key {
            Key::ArrowLeft => Vec2 { x: -1.0, y: 0.0 },
            Key::ArrowRight => Vec2 { x: 1.0, y: 0.0 },
            Key::ArrowDown => Vec2 { x: 0.0, y: -1.0 },
            Key::ArrowUp => Vec2 { x: 0.0, y: 1.0 },
            Key::Enter | Key::Escape => Vec2::default(),
            _ => return,
        };
        let enter = key == Key::Enter;
        let step = |pitch: f64, default: f64| {
            let fraction = snap_settings.peek().snap_fraction;
            if fraction < 0.0 {
                -fraction
            } else if fraction > 0.0 {
                pitch * fraction
            } else {
                default
            }
        };
        let position = |center: Vec2, pitch: Vec2, default: Vec2| Vec2 {
            x: center.x + delta.x * step(pitch.x, default.x),
            y: center.y + delta.y * step(pitch.y, default.y),
        };
        let center = |at: Vec2, pitch: Vec2| {
            if enter {
                return at;
            }
            position(
                at,
                pitch,
                Vec2 {
                    x: pitch.x * 0.25,
                    y: pitch.y * 0.25,
                },
            )
        };
        match (interaction.current(), key) {
            (None, Key::Escape) if transform_tool.peek().is_some() => transform_tool.set(None),
            (_, Key::Escape) | (None, _) => return,
            (Some(CanvasMode::PlacingMatrix), _) => {
                let Some(active) = matrix_placement.placement.as_ref() else {
                    return;
                };
                let request = objects::MatrixPlacementMove {
                    owner: active.owner.clone(),
                    center: center(active.matrix.origin, active.matrix.pitch),
                };
                if enter {
                    matrix_placement.on_commit
                } else {
                    matrix_placement.on_move
                }
                .call(request);
            }
            (Some(CanvasMode::PlacingMirroredPair), _) => {
                let Some(active) = mirrored_pair.placement.as_ref() else {
                    return;
                };
                let request = objects::MirroredPairMove {
                    owner: active.owner.clone(),
                    center: center(active.pair.center, active.pair.matrix.pitch),
                };
                if enter {
                    mirrored_pair.on_commit
                } else {
                    mirrored_pair.on_move
                }
                .call(request);
            }
            (Some(CanvasMode::PlacingPart), _) => {
                if let Some(active) = placement.projection.as_ref() {
                    if enter {
                        placement.on_commit.call(active.pending.at);
                    } else {
                        placement.on_move.call(position(
                            active.pending.at,
                            Vec2 { x: 19.05, y: 19.05 },
                            Vec2 { x: 0.1, y: 0.1 },
                        ));
                    }
                }
            }
            _ => return,
        }
        event.prevent_default();
    };
    let key_up = move |event| input.keyup(event);
    (keyboard, key_up)
}

fn use_view_commands(
    on_layout_view_mode: EventHandler<bool>,
    toggle_footprints: EventHandler<()>,
    layout_state: LayoutWorkspaceState,
    mut objects_open: Signal<bool>,
    mut inspect_open: Signal<bool>,
    mut objects_panel_settings: Signal<PanelSettings>,
) -> Vec<Command> {
    let on_2d = use_callback(move |()| on_layout_view_mode.call(false));
    let on_3d = use_callback(move |()| on_layout_view_mode.call(true));
    let mut add_open = layout_state.add_object_menu_open();
    let on_add_object = use_callback(move |()| {
        if is_compact_viewport() {
            inspect_open.set(false);
            objects_open.set(true);
        } else {
            let mut current = objects_panel_settings();
            current.mode = PanelMode::Pinned;
            objects_panel_settings.set(current);
        }
        add_open.set(true);
    });
    vec![
        Command {
            group: "View",
            label: "2D".into(),
            reason: None,
            hint: None,
            on_select: on_2d,
        },
        Command {
            group: "View",
            label: "3D assembly".into(),
            reason: None,
            hint: None,
            on_select: on_3d,
        },
        Command {
            group: "View",
            label: "Footprints".into(),
            reason: None,
            hint: None,
            on_select: toggle_footprints,
        },
        Command {
            group: "Current Workspace",
            label: "Add object".into(),
            reason: None,
            hint: None,
            on_select: on_add_object,
        },
    ]
}

fn canvas_layers() -> Element {
    rsx! {
        CanvasLayers {
            initially_open: false,
            trigger_label: "Canvas visibility".to_owned(),
            trigger_id: String::from("m1-layers-trigger"),
            list_id: String::from("m1-layers-list"),
            groups: layout_groups(),
        }
    }
}

fn snap_dock(
    layout_state: LayoutWorkspaceState,
    layout_snap_intent: EventHandler<LayoutSnapIntent>,
) -> Element {
    rsx! {
        objects::LayoutSnapDock {
            settings: layout_state.snap_settings().read().clone(),
            open_menu: layout_state.command_menu(),
            on_snap_intent: layout_snap_intent,
            handles_visible: layout_state.transform_handles()(),
            on_toggle_handles: EventHandler::new(move |visible| layout_state.transform_handles().set(visible)),
        }
    }
}

fn canvas_status_pills(
    document: &ProjectDoc,
    part_placement: &PartPlacementSession,
    selection: &crate::workspace::scene::CanvasSelectionState,
    layout_state: LayoutWorkspaceState,
) -> Element {
    let field_preview = use_context::<boardstudio_web_ui_model::state::FieldPreview>().0;
    let placement_pill = part_placement.projection.as_ref().map(|placement| {
        rsx! {
            div {
                class: "pointer-events-none absolute right-[17px] bottom-[62px] flex items-center gap-2 rounded-sm border border-border bg-card px-[9px] py-[7px] text-[10px] text-muted-foreground shadow-[0_4px_14px_#24373312]",
                role: "status",
                {format!("Place {}", boardstudio_web_parts::parts::placement_label(&placement.pending.definition))}
                if let Some(layout_name) = placement
                    .owner
                    .layout_id
                    .as_ref()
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
        if (layout_state.pending_splay_origin_pick())().is_some() {
            div {
                class: "pointer-events-none absolute right-[17px] bottom-[62px] flex items-center gap-2 rounded-sm border border-border bg-card px-[9px] py-[7px] text-[10px] text-muted-foreground shadow-[0_4px_14px_#24373312]",
                role: "status",
                "Pick splay origin · Click the canvas · Esc cancels"
            }
        }
        if (layout_state.pending_anchor_pick())().is_some() {
            div {
                class: "pointer-events-none absolute right-[17px] bottom-[62px] flex items-center gap-2 rounded border border-border bg-card px-2 py-1.5 text-[10px] text-muted-foreground shadow-sm",
                role: "status",
                "Pick anchor key · Click a key · Esc cancels"
            }
        }
        if let Some(state) = field_preview() {
            div {
                class: "pointer-events-none absolute right-[17px] bottom-[62px] flex items-center gap-2 rounded border border-border bg-card px-2 py-1.5 text-[10px] font-semibold text-warning shadow-sm",
                role: "status",
                "data-field-preview-hint": "",
                "{state.hint}"
            }
        }
        if !(layout_state.assembly_3d())()
            && let Some(badge) = selection.canvas_anchor_badge.as_ref()
        {
            div {
                class: "pointer-events-none absolute bottom-[62px] left-3 flex items-center gap-1.5 rounded border border-border bg-card px-2 py-1.5 font-mono text-[11px] text-geometry-part shadow-sm",
                "data-canvas-anchor-readout": "",
                "Placed from {badge.label}"
            }
        }
    }
}
