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
use crate::layout_matrix_relations::{matrix_context_relations, relation_target_request};
use crate::matrix_relations::{DepartureAction, MatrixRelations};
use crate::matrix_transform_operation::MatrixTransformFields;
use crate::objects::close_layout_command_menu;
use crate::objects::{
    self, LayoutAlignState, LayoutCommandMenu, LayoutSnapIntent, LayoutToolbarConfig,
    LayoutTransformActions, LayoutWorkspaceState, TreeContext, TreeSelectRequest,
    publish_layout_target, use_existing_half, use_key_size, use_layout_toolbar_parts,
};
use crate::outline::OutlineVersionInspector;
use crate::part_placement::PartPlacementSession;
use crate::workspace::canvas_adapter::{
    CanvasAdapter, CanvasSurface, PlacementSessions, build_canvas_pointer, use_canvas_surface,
};
use crate::workspace::input::LayoutInput;
use crate::workspace::runtime_providers::{
    LayoutRuntimeBundle, LayoutRuntimeHandle, board_visible_parts,
};
use crate::workspace::scene::{
    Stage3dBridge, render_layout_canvas, use_canvas_selection_state, use_live_stage_3d_bridge,
    use_outline_overlay,
};
use crate::workspace::selection_handlers::{
    layout_owner_is_current, tree_select_to_ui, use_command_toolbar_setup,
};
use boardstudio_application::{AcceptedSnapshot, ReadModel, Scope, SelectionMode};
use boardstudio_model::model::{CornerStyle, Operation, OutlineFeature, ProjectDoc, Vec2};
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    finding_navigation::{
        layout_finding_return_is_current, layout_findings_for_display, presented_findings,
    },
    selection::{self, SelectionAdapter},
    state::{FieldPreview, LayoutOwnerIdentity},
    tree, use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_navigation::CanvasNavigationState,
    canvas_status_footer::{AnchorStatus, CanvasBottomDock, StatusFooter},
    canvas_surface::{SceneBounds, WorkspaceCanvasInput, use_workspace_canvas},
    findings_inspector::FindingNavigator,
    inspector_primitives::{
        DisclosureCard, KeyValueRow, RelationCard, RelationLine, ScopeBreadcrumb, ScopeCrumb,
        SectionHeading, StatusBadgeTone, SummaryCard,
    },
    keyboard::stop_space_pan,
    objects_tree::SharedObjectsTree,
    panels::{WorkspacePanelSettings, WorkspacePanelTabs, pin_inspector_on_desktop},
    ui::button::{Button, ButtonVariant},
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
    canvas_aria_label: &'static str,
    transform: LayoutTransformActions,
    on_view_mode: EventHandler<bool>,
    on_selection_kind: EventHandler<objects::LayoutSelectionKind>,
    on_snap_intent: EventHandler<LayoutSnapIntent>,
    on_open_inspector: EventHandler<()>,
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
) -> Element {
    let store = use_app_store();
    let _ = store.snapshot_meta.read();
    let _ = store.document.read();
    let _ = store.scene.read();
    let _ = store.selection.read();
    let _ = store.display_preview.read();
    let _ = store.snap_guide.read();
    let _ = store.layers.hidden.read();
    let _ = store.layers.footprints.read();
    let _ = store.panels.objects_open.read();
    let _ = store.panels.inspector_open.read();

    let bundle = use_context::<LayoutRuntimeHandle>().current();
    // Subscribe to camera only when a camera-dependent interactive overlay
    // (outline editor, part placement, or matrix/part rail) is mounted;
    // otherwise LayoutSvgViewport handles zoom/pan directly with zero
    // workspace or scene re-renders.
    let needs_overlay_camera = bundle.outline_inspector.is_some()
        || bundle.part_placement.projection.is_some()
        || bundle.matrix_transform_inspector.is_active();
    if needs_overlay_camera {
        let _ = store.camera.read();
    }
    let adapter = use_context::<SelectionAdapter>();
    let panels = use_context::<WorkspacePanelSettings>();
    let canvas_navigation = use_context::<CanvasNavigationState>();
    let layout_state = bundle.layout_state;
    let runtime = store.runtime();

    use_drop(move || {
        layout_state.on_leave_layout();
    });

    let model = Rc::new(runtime.model());
    let document = store.resolved_document_or(&snapshot);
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

    let canvas_out = use_workspace_canvas(WorkspaceCanvasInput {
        store,
        model: &model,
        snapshot: &snapshot,
        document: document.clone(),
        scene: scene.clone(),
        render_scope: &render_scope,
        layout_owner: &owner,
        active_workspace: Workspace::Layout,
        assembly_3d: layout_state.assembly_3d(),
        gesture_host: None,
        workspace_bounds: None,
        selection_bounds: None,
    });

    let ctx = use_layout_view(
        store,
        &bundle,
        &adapter,
        &panels,
        &snapshot,
        &model,
        &render_scope,
        &owner,
        &canvas_out.scene_bounds,
    );

    let visible = board_visible_parts(&document, &model.active_board_id);
    let visible_ids: Vec<String> = visible.iter().map(|part| part.id.clone()).collect();
    let interaction_version = use_signal(|| 0_u64);
    let pointer = build_canvas_pointer(
        render_scope.clone(),
        owner.clone(),
        visible_ids.clone(),
        canvas_out.svg.clone(),
        canvas_out.scene_bounds.canvas_bounds(),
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
                svg: canvas_out.svg.clone(),
                adapter: adapter.clone(),
                interaction: bundle.input.interaction(),
                scope: render_scope.clone(),
                owner: owner.clone(),
                workspace: store.workspace,
                bounds: canvas_out.scene_bounds.canvas_bounds(),
                tree_cell_anchor: bundle.tree_cell_anchor.clone(),
                layout_state,
                transform_inspector: Some(bundle.matrix_transform_inspector.clone()),
                range_ids: Rc::new(visible_ids),
            },
            navigation: canvas_navigation,
            placement: Some(PlacementSessions {
                part: bundle.part_placement.clone(),
                matrix: bundle.matrix_placement.clone(),
                mirrored_pair: bundle.mirrored_pair.clone(),
            }),
            interaction_version: Some(interaction_version),
        },
        canvas_out.mount,
        keyboard,
        key_up,
    );
    let mut input = bundle.input;
    let layout_keyboard = handlers.keyboard;
    input.keyboard.set(Some(layout_keyboard));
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
        &canvas_out.scene_bounds,
        canvas_out.surface_size,
        bundle.outline_inspector.as_ref(),
    );
    let field_preview = use_context::<FieldPreview>();
    let viewport_3d_bridge = boardstudio_web_ui_shared::viewport_3d::use_viewport_3d_bridge();
    use_context_provider(|| viewport_3d_bridge.clone());
    let live_stage_3d = use_live_stage_3d_bridge(
        viewport_3d_bridge,
        runtime.clone(),
        document.clone(),
        scene.clone(),
        &render_scope.board_id,
    );
    let stage_3d = try_use_context::<Rc<Stage3dBridge>>();
    let canvas = render_layout_canvas(
        crate::workspace::scene::LayoutCanvasInputs {
            store,
            layout_state,
            scope: &render_scope,
            snapshot: &snapshot,
            model: &model,
            owner: &owner,
            adapter: &adapter,
            camera: &canvas_out.scene_bounds,
            svg: &canvas_out.svg,
            zoom_surface_size: canvas_out.surface_size,
            handlers: &handlers,
            pointer: &pointer,
            bundle: &bundle,
            overlay: &overlay,
            selection: &ctx.selection,
            transform_actions: &ctx.transform,
            canvas_aria_label: ctx.canvas_aria_label,
            visible: &visible,
        },
        || {
            canvas_status_pills(
                &document,
                &bundle.part_placement,
                layout_state,
                field_preview,
            )
        },
        stage_3d.as_deref().or(Some(&live_stage_3d)),
    );
    let assembly_3d = layout_state.assembly_3d()();
    let anchor_status = ctx.selection.canvas_anchor_badge.as_ref().map(|badge| {
        let short = badge
            .label
            .split(" · ")
            .next()
            .unwrap_or(&badge.label)
            .to_owned();
        AnchorStatus {
            label: short,
            detail: anchor_readout_text(&badge.label),
        }
    });
    let dock = if assembly_3d {
        // CanvasDockState's 3D summary has no Anchor input. Render the shared dock
        // directly with Layout's Anchor status and its context-provided 3D controls.
        let findings = layout_findings_for_display(
            &snapshot.scene.findings,
            model
                .display_preview
                .as_ref()
                .map(|preview| preview.findings.as_slice()),
        );
        let footer = StatusFooter::from_findings(&presented_findings(&findings, &document));
        rsx! {
            CanvasBottomDock {
                findings_errors: footer.errors,
                findings_warnings: footer.warnings,
                findings_detail: footer.detail,
                anchor: anchor_status,
                view_mode: Some(assembly_3d),
                on_view_mode: Some(ctx.on_view_mode),
            }
        }
    } else {
        canvas_out
            .dock_state
            .render(anchor_status, Some(assembly_3d), Some(ctx.on_view_mode))
    };
    let ctx = Rc::new(ctx);
    let inspector_data = LayoutInspectorData(ctx.clone());
    let has_selection_context =
        bundle.matrix_transform_inspector.is_active() || ctx.component_inspector.is_some();
    let existing_half = use_existing_half(runtime.clone(), store.workspace);
    let actions = try_use_context::<WorkbenchActions>();
    let browse_parts = on_browse_parts.or_else(|| actions.map(|a| a.browse_parts));
    let on_open_outline = {
        let scope = render_scope.clone();
        let on_open_inspector = ctx.on_open_inspector;
        let on_select = actions.map(|a| a.select_tree);
        use_callback(move |()| {
            if let Some(on_select) = on_select {
                on_select.call(tree_select_to_ui(TreeSelectRequest {
                    scope: scope.clone(),
                    context: TreeContext::Outline {
                        board_id: scope.board_id.clone(),
                    },
                    mode: SelectionMode::Replace,
                    outline_action: None,
                }));
            }
            on_open_inspector.call(());
        })
    };

    let objects = rsx! {
        LayoutBoardPanel {
            scope: render_scope.clone(),
            on_edit_outline: on_open_outline,
        }
    };
    let inspector = rsx! {
        LayoutInspector {
            data: inspector_data,
            on_browse_parts: browse_parts,
            on_edit_outline: on_open_outline,
        }
    };
    let canvas_overlay = rsx! {
        objects::AddMatrixSurface {
            matrix_setup: bundle.matrix_setup.clone(),
            mirrored_pair: bundle.mirrored_pair.clone(),
            guide_covering_single: guide.active,
        }
        if let Some(projection) = existing_half.projection.clone() {
            div { class: "absolute top-2 left-2 z-13 w-[min(360px,calc(100%-16px))]",
                objects::ExistingHalfSetup {
                    projection,
                    on_cancel: existing_half.on_cancel,
                    on_create: existing_half.on_create,
                }
            }
        }
    };

    let (toolbar_triggers, toolbar_shelf, toolbar_shelf_open) =
        use_layout_toolbar_parts(LayoutToolbarConfig {
            command_label: "Layout commands".to_owned(),
            menu_owner_key: format!("{owner:?}"),
            open_menu: layout_state.command_menu(),
            selection_kind: layout_state.selection_kind()(),
            snap_settings: layout_state.snap_settings().into(),
            transform: ctx.transform.clone(),
            align: ctx.layout_align.clone(),
            add_controls: Some(rsx! {
                LayoutAddControls {
                    open_menu: layout_state.command_menu(),
                    can_add_matrix: bundle.matrix_setup.can_open,
                    on_add_matrix: bundle.matrix_setup.on_open,
                    can_mirror_half: existing_half.can_open,
                    on_mirror_half: existing_half.on_open,
                    on_browse_parts: browse_parts,
                    on_open_outline,
                }
            }),
            view_controls: Some(
                rsx! { LayoutViewControls { handles: layout_state.transform_handles() } },
            ),
            on_selection_kind: ctx.on_selection_kind,
            on_snap_intent: ctx.on_snap_intent,
            has_selection_context,
            show_relationships: true,
            on_show_relationships: ctx.on_open_inspector,
            visible: !guide.active,
        });
    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Layout,
            panel_tabs: WorkspacePanelTabs::for_workspace(Workspace::Layout),
            objects: Some(objects),
            inspector: Some(inspector),
            toolbar: Some(toolbar_triggers),
            toolbar_shelf,
            toolbar_shelf_open,
            canvas,
            canvas_overlay: Some(canvas_overlay),
            status: Some(dock),
            guide,
        }
    }
}

#[component]
fn LayoutAddControls(
    open_menu: Signal<Option<LayoutCommandMenu>>,
    can_add_matrix: bool,
    on_add_matrix: EventHandler<()>,
    can_mirror_half: bool,
    on_mirror_half: EventHandler<()>,
    on_browse_parts: Option<EventHandler<()>>,
    on_open_outline: EventHandler<()>,
) -> Element {
    rsx! {
        div { class: "layout-toolbar-controls", role: "group", aria_label: "Add to board",
            button {
                r#type: "button",
                class: "layout-toolbar-control",
                disabled: !can_add_matrix,
                onclick: move |_| {
                    close_layout_command_menu(open_menu);
                    on_add_matrix.call(());
                },
                "Matrix"
            }
            button {
                r#type: "button",
                class: "layout-toolbar-control",
                disabled: !can_mirror_half,
                title: (!can_mirror_half).then_some("No unpaired layouts available to mirror"),
                onclick: move |_| {
                    close_layout_command_menu(open_menu);
                    on_mirror_half.call(());
                },
                "Mirror half"
            }
            button {
                r#type: "button",
                class: "layout-toolbar-control",
                disabled: on_browse_parts.is_none(),
                onclick: move |_| {
                    close_layout_command_menu(open_menu);
                    if let Some(browse) = on_browse_parts {
                        browse.call(());
                    }
                },
                "Part…"
            }
            button {
                r#type: "button",
                class: "layout-toolbar-control",
                onclick: move |_| {
                    close_layout_command_menu(open_menu);
                    on_open_outline.call(());
                },
                "Outline…"
            }
        }
    }
}

#[component]
fn LayoutBoardPanel(scope: Scope, on_edit_outline: EventHandler<()>) -> Element {
    let store = use_app_store();
    let adapter = use_context::<SelectionAdapter>();
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let actions = try_use_context::<WorkbenchActions>();
    let runtime = store.runtime();
    let pair_created = bundle.pair_created_selection;
    let on_toggle_extra = {
        let mut pair_created = pair_created;
        let scope = scope.clone();
        use_callback(move |()| {
            if pair_created
                .peek()
                .as_ref()
                .is_some_and(|created| created.scope.board_location_eq(&scope))
            {
                pair_created.set(None);
            }
        })
    };
    let on_select = {
        let runtime = runtime.clone();
        let select_tree = actions.map(|a| a.select_tree);
        use_callback(move |req: tree::TreeSelectRequest| {
            let outline_action = req.activate_outline.and_then(|activation| {
                let model = runtime.model();
                let snapshot = model.accepted.as_ref()?;
                if snapshot.token != activation.token
                    || snapshot.document.revision != activation.revision
                {
                    return None;
                }
                crate::outline_lifecycle::OutlineAction::for_tree(
                    snapshot,
                    &req.scope,
                    req.scope.scope_epoch,
                    &req.context,
                )
            });
            if let Some(select_tree) = select_tree {
                select_tree.call(tree_select_to_ui(TreeSelectRequest {
                    scope: req.scope,
                    context: req.context,
                    mode: req.mode,
                    outline_action,
                }));
            }
        })
    };
    let on_row_selected = {
        let runtime = runtime.clone();
        let layout_target = bundle.layout_target;
        use_callback(move |(scope, context): (Scope, TreeContext)| {
            publish_layout_target(&runtime, Some(layout_target), &scope, &context);
        })
    };
    let Some(snapshot) = store.accepted_snapshot() else {
        return rsx! {};
    };
    let document = store.resolved_document_or(&snapshot);
    let board = document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id);
    let board_name = board
        .map(|b| b.name.clone())
        .unwrap_or_else(|| "Board".to_owned());
    let board_part_ids: HashSet<_> = board
        .into_iter()
        .flat_map(|b| b.part_ids.iter().map(String::as_str))
        .collect();
    let visible_matrices = tree::visible_matrices(&document, &scope.board_id, &board_part_ids);
    let key_count: u64 = visible_matrices
        .into_iter()
        .map(tree::matrix_key_count)
        .sum();
    let layout_count = document
        .layouts
        .iter()
        .filter(|layout| layout.board_id == scope.board_id)
        .count();
    let summary_badge = if layout_count > 1 {
        format!("{key_count} keys · Split")
    } else {
        format!("{key_count} keys")
    };
    let board_outline = document
        .board_outlines
        .iter()
        .find(|entry| entry.board_id == scope.board_id);
    let active_version = board_outline.and_then(|entry| {
        entry
            .active_version_id
            .as_ref()
            .and_then(|id| entry.versions.iter().find(|v| v.id == *id))
    });
    let is_custom_outline = active_version.is_some();
    let mode_label = if is_custom_outline {
        "Custom"
    } else {
        "Auto-fit"
    };
    let active_features: Vec<&OutlineFeature> = if let Some(version) = active_version {
        version.geometry.features.iter().collect()
    } else {
        board
            .into_iter()
            .flat_map(|b| b.outline_ids.iter())
            .filter_map(|id| document.outline.iter().find(|f| f.id() == id.as_str()))
            .collect()
    };
    let outline_padding = active_features
        .iter()
        .find_map(|feature| match feature {
            OutlineFeature::PartEnvelope { margin, .. } => Some(*margin),
            _ => None,
        })
        .map_or_else(|| "—".to_owned(), |margin| format!("{margin:.1} mm"));
    let radius_mm = active_version
        .map(|v| &v.geometry.settings)
        .or_else(|| {
            board_outline
                .and_then(|entry| entry.generated_last_valid.as_ref())
                .map(|snap| &snap.settings)
        })
        .map_or(0.0, |settings| match settings.corners {
            CornerStyle::Sharp => 0.0,
            CornerStyle::Fillet | CornerStyle::Chamfer => settings.size,
        });
    let outline_subtitle =
        format!("{mode_label} · {outline_padding} pad · {radius_mm:.1} mm radius");
    let cutouts: Vec<(String, String)> = active_features
        .iter()
        .enumerate()
        .filter_map(|(index, feature)| match feature {
            OutlineFeature::Rect {
                size, operation, ..
            } => Some((
                match operation {
                    Operation::Add => format!("Rectangle addition {}", index + 1),
                    Operation::Subtract => format!("Cutout {}", index + 1),
                },
                format!("{:.1} × {:.1} mm", size.x, size.y),
            )),
            OutlineFeature::Polygon {
                points, operation, ..
            } => Some((
                match operation {
                    Operation::Add => format!("Polygon addition {}", index + 1),
                    Operation::Subtract => format!("Cutout {}", index + 1),
                },
                format!("{} pts", points.len()),
            )),
            OutlineFeature::PartEnvelope { .. } => None,
        })
        .collect();

    let created_pair = pair_created();
    let extra_expanded = created_pair
        .as_ref()
        .filter(|created| {
            created.scope.session_epoch == snapshot.session_epoch
                && created.scope.document_id == document.id
                && created.scope.board_id == scope.board_id
        })
        .map(|created| {
            BTreeSet::from([
                format!("half:{}", created.left_layout_id),
                format!("half:{}", created.right_layout_id),
                format!("matrix:{}", created.left_matrix_id),
                format!("matrix:{}", created.right_matrix_id),
            ])
        });
    let on_navigate = actions.map(|a| a.navigate).unwrap_or_default();
    let on_nudge = actions.map(|a| a.nudge_tree).unwrap_or_default();
    let outline_selected = adapter
        .selected_context
        .read()
        .as_ref()
        .is_some_and(|sel| matches!(sel.context, TreeContext::Outline { .. }));

    rsx! {
        div { class: "od-panel-stack gap-2",
            SummaryCard {
                title: board_name,
                badge: summary_badge,
                badge_tone: StatusBadgeTone::Ready,
                subtitle: outline_subtitle,
                class: "mb-1".to_owned(),
                div { class: "mt-2 grid gap-2",
                    KeyValueRow { label: "Outline".to_owned(), value: mode_label.to_owned() }
                    Button {
                        variant: ButtonVariant::Secondary,
                        button_type: "button",
                        class: "justify-self-start",
                        onclick: move |_| on_edit_outline.call(()),
                        "Edit outline"
                    }
                }
            }
            section { class: "od-panel-section",
                SharedObjectsTree {
                    selected_context: adapter.selected_context,
                    on_select,
                    on_navigate,
                    on_nudge,
                    header_action: None,
                    top_slot: None,
                    placement_error: bundle.placement_error(),
                    hide_tree: false,
                    extra_expanded,
                    on_toggle_extra: Some(on_toggle_extra),
                    on_row_selected: Some(on_row_selected),
                    title: Some("Assembly & parts"),
                    embedded: true,
                }
            }
            section { class: "od-panel-section",
                SectionHeading { title: "Outlines & cutouts".to_owned() }
                div { class: "grid gap-0.5",
                    button {
                        r#type: "button",
                        class: if outline_selected { "objects-tree-item is-selected" } else { "objects-tree-item" },
                        onclick: move |_| on_edit_outline.call(()),
                        span { class: "objects-tree-glyph",
                            svg {
                                view_box: "0 0 16 16",
                                fill: "none",
                                stroke: "currentColor",
                                stroke_width: "1.3",
                                "aria-hidden": "true",
                                path { d: "M3 3h10v10H3zM6 6h4M6 9h4" }
                            }
                        }
                        span { class: "objects-tree-label", "Board edge" }
                        span { class: "objects-tree-meta", "{mode_label} · {radius_mm:.1} mm radius" }
                    }
                    for (index, (label, meta)) in cutouts.into_iter().enumerate() {
                        button {
                            key: "cutout-{index}",
                            r#type: "button",
                            class: "objects-tree-item pl-4",
                            onclick: move |_| on_edit_outline.call(()),
                            span { class: "objects-tree-glyph",
                                svg {
                                    view_box: "0 0 16 16",
                                    fill: "none",
                                    stroke: "currentColor",
                                    stroke_width: "1.3",
                                    "aria-hidden": "true",
                                    rect { x: "3", y: "4", width: "10", height: "8", rx: "1" }
                                }
                            }
                            span { class: "objects-tree-label", "{label}" }
                            span { class: "objects-tree-meta", "{meta}" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn LayoutViewControls(mut handles: Signal<bool>) -> Element {
    let layers = use_app_store().layers;
    let mut hidden = layers.hidden;
    let mut footprints = layers.footprints;
    let handles_visible = handles();
    rsx! {
        div { class: "layout-toolbar-controls", role: "group", aria_label: "Canvas visibility",
            for layer in ["Keys", "Components", "Keycaps", "Footprints", "Board"] {
                {
                    let visible = !hidden.read().contains(layer)
                        && (layer != "Footprints" || footprints());
                    rsx! {
                        button {
                            key: "{layer}",
                            r#type: "button", class: "layout-toolbar-control", aria_pressed: visible,
                            onclick: move |_| {
                                if layer == "Footprints" {
                                    if !visible && hidden.peek().contains(layer) {
                                        hidden.write().remove(layer);
                                    }
                                    footprints.set(!visible);
                                } else if visible {
                                    hidden.write().insert(layer.to_owned());
                                } else {
                                    hidden.write().remove(layer);
                                }
                            },
                            "{layer}"
                        }
                    }
                }
            }
            button {
                r#type: "button", class: "layout-toolbar-control", aria_pressed: handles_visible,
                onclick: move |_| handles.set(!handles_visible),
                "Canvas handles"
            }
        }
    }
}

fn build_layout_scope_crumbs(
    document: &ProjectDoc,
    board_id: &str,
    selected: Option<&TreeContext>,
) -> Vec<(ScopeCrumb, TreeContext)> {
    let board_ctx = TreeContext::Board {
        board_id: board_id.to_owned(),
    };
    let Some(selected) = selected else {
        return vec![(
            ScopeCrumb {
                id: "board".to_owned(),
                label: "Board".to_owned(),
                current: true,
            },
            board_ctx,
        )];
    };
    let mut entries: Vec<(String, String, TreeContext)> =
        vec![("board".to_owned(), "Board".to_owned(), board_ctx.clone())];
    let push_half_and_matrix = |entries: &mut Vec<(String, String, TreeContext)>,
                                matrix_id: &str| {
        if let Some(layout) = document
            .layouts
            .iter()
            .find(|l| l.board_id == board_id && l.matrix_ids.iter().any(|id| id == matrix_id))
        {
            entries.push((
                format!("half:{}", layout.id),
                layout.name.clone(),
                TreeContext::LayoutGroup {
                    board_id: board_id.to_owned(),
                    layout_ids: vec![layout.id.clone()],
                },
            ));
        }
        let matrix_label = document
            .matrices
            .iter()
            .find(|m| m.id == matrix_id)
            .map(|m| {
                m.name
                    .clone()
                    .unwrap_or_else(|| format!("Matrix {}×{}", m.rows, m.columns))
            })
            .unwrap_or_else(|| matrix_id.to_owned());
        entries.push((
            format!("matrix:{matrix_id}"),
            matrix_label,
            TreeContext::Matrix {
                matrix_id: matrix_id.to_owned(),
            },
        ));
    };
    match selected {
        TreeContext::Board { .. } => {}
        TreeContext::Outline { .. } | TreeContext::OutlineVersion { .. } => {
            entries.push((
                "outline".to_owned(),
                "Board outline".to_owned(),
                TreeContext::Outline {
                    board_id: board_id.to_owned(),
                },
            ));
        }
        TreeContext::LayoutGroup { layout_ids, .. } => {
            let label = layout_ids
                .first()
                .and_then(|id| document.layouts.iter().find(|l| &l.id == id))
                .map(|l| l.name.clone())
                .unwrap_or_else(|| "Half".to_owned());
            entries.push(("half".to_owned(), label, selected.clone()));
        }
        TreeContext::Matrix { matrix_id } => {
            push_half_and_matrix(&mut entries, matrix_id);
        }
        TreeContext::Row { matrix_id, row } => {
            push_half_and_matrix(&mut entries, matrix_id);
            entries.push((
                format!("row:{matrix_id}:{row}"),
                format!("Row {}", row + 1),
                selected.clone(),
            ));
        }
        TreeContext::Column { matrix_id, column } => {
            push_half_and_matrix(&mut entries, matrix_id);
            entries.push((
                format!("col:{matrix_id}:{column}"),
                format!("Col {}", column + 1),
                selected.clone(),
            ));
        }
        TreeContext::Key {
            matrix_id,
            row,
            column,
        } => {
            push_half_and_matrix(&mut entries, matrix_id);
            entries.push((
                format!("col:{matrix_id}:{column}"),
                format!("Col {}", column + 1),
                TreeContext::Column {
                    matrix_id: matrix_id.clone(),
                    column: *column,
                },
            ));
            entries.push((
                format!("key:{matrix_id}:{row}:{column}"),
                format!("R{} C{}", row + 1, column + 1),
                selected.clone(),
            ));
        }
        TreeContext::Component {
            part_id, matrix_id, ..
        } => {
            if let Some(matrix_id) = matrix_id {
                push_half_and_matrix(&mut entries, matrix_id);
            } else if let Some(part_id) = part_id
                && let Some(layout) = document
                    .layouts
                    .iter()
                    .find(|l| l.board_id == board_id && l.part_ids.contains(part_id))
            {
                entries.push((
                    format!("half:{}", layout.id),
                    layout.name.clone(),
                    TreeContext::LayoutGroup {
                        board_id: board_id.to_owned(),
                        layout_ids: vec![layout.id.clone()],
                    },
                ));
            }
            let part_label = part_id
                .as_deref()
                .and_then(|id| document.parts.iter().find(|p| p.id == id))
                .map(|p| {
                    if p.reference.is_empty() {
                        p.id.clone()
                    } else {
                        p.reference.clone()
                    }
                })
                .unwrap_or_else(|| "Part".to_owned());
            entries.push((
                format!("part:{}", part_id.as_deref().unwrap_or("selected")),
                part_label,
                selected.clone(),
            ));
        }
        _ => {}
    }
    let last_index = entries.len().saturating_sub(1);
    entries
        .into_iter()
        .enumerate()
        .map(|(index, (id, label, ctx))| {
            (
                ScopeCrumb {
                    id,
                    label,
                    current: index == last_index,
                },
                ctx,
            )
        })
        .collect()
}

#[component]
fn LayoutInspector(
    data: LayoutInspectorData,
    #[props(default)] on_browse_parts: Option<EventHandler<()>>,
    on_edit_outline: EventHandler<()>,
) -> Element {
    let store = use_app_store();
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let actions = try_use_context::<WorkbenchActions>();
    let ctx = &data.0;
    let layout_state = bundle.layout_state;
    let interaction = bundle.input.interaction();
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
        scope: current_scope.clone(),
        token: model.accepted.as_ref().map(|s| s.token),
        revision: model.accepted.as_ref().map(|s| s.document.revision),
        workspace: Workspace::Layout,
    };
    let selected_tree_context = &ctx.selection.selected_tree_context;
    let relation_scope = selected_tree_context
        .as_ref()
        .map(|selected| selected.scope.clone())
        .or(current_scope);
    let on_select_context = actions.map(|a| a.select_tree).unwrap_or_default();
    let mut return_target = matrix_relationship_escape_target;
    let on_matrix_relationship_escape = use_callback(move |request: TreeSelectRequest| {
        return_target.set(None);
        on_select_context.call(tree_select_to_ui(request));
    });
    let relation_handler = |track_escape: bool| {
        let runtime = runtime.clone();
        let relation_scope = relation_scope.clone();
        let mut relation_escape_target = matrix_relationship_escape_target;
        move |context: TreeContext| {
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
            if track_escape && matches!(request.context, TreeContext::Component { .. }) {
                relation_escape_target.set(Some(request.clone()));
            }
            on_select_context.call(tree_select_to_ui(request));
        }
    };
    let on_navigate_relation = use_callback(relation_handler(true));
    let on_open_relation_context = use_callback(relation_handler(false));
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
        (nav.return_target)().as_ref().is_some_and(|target| {
            layout_finding_return_is_current(&model, &owner, selected_tree_context.as_ref(), target)
        })
    });

    let crumb_entries: Vec<(ScopeCrumb, TreeContext)> = model
        .accepted
        .as_ref()
        .map(|snap| {
            build_layout_scope_crumbs(
                &snap.document,
                &model.active_board_id,
                selected_tree_context.as_ref().map(|s| &s.context),
            )
        })
        .unwrap_or_default();
    let crumbs: Vec<ScopeCrumb> = crumb_entries.iter().map(|(c, _)| c.clone()).collect();
    let on_select_crumb = {
        let relation_scope = relation_scope.clone();
        let crumb_targets: Vec<(String, TreeContext)> = crumb_entries
            .into_iter()
            .map(|(crumb, ctx)| (crumb.id, ctx))
            .collect();
        EventHandler::new(move |crumb_id: String| {
            let Some(scope) = relation_scope.clone() else {
                return;
            };
            let Some((_, target)) = crumb_targets.iter().find(|(id, _)| *id == crumb_id) else {
                return;
            };
            on_select_context.call(tree_select_to_ui(TreeSelectRequest {
                scope,
                context: target.clone(),
                mode: SelectionMode::Replace,
                outline_action: None,
            }));
        })
    };

    let mut departure_error = use_signal(|| None::<(u64, String)>);
    let relation_owner = crate::use_owner_generation(selected_tree_context);
    let on_reset_departure = {
        let controller = matrix_transform_inspector.clone();
        use_callback(move |()| {
            departure_error.set(
                controller
                    .run_departure(DepartureAction::Reset)
                    .and_then(Result::err)
                    .map(|msg| (relation_owner, msg)),
            );
        })
    };
    let matrix_inspector_active = bundle.matrix_inspector.is_active();
    let inline_relations_slot = matrix_relations.as_ref().map(|relations| {
        let mut rows: Vec<_> = relations
            .structure
            .iter()
            .filter(|item| {
                !item.value.is_empty() && !(matrix_inspector_active && item.label == "Linked half")
            })
            .enumerate()
            .map(|(index, item)| {
                let on_select = if item.opens_editor {
                    on_open_relation_context
                } else {
                    on_navigate_relation
                };
                rsx! {
                    LayoutStructureRelationLine {
                        key: "rel-struct-{index}",
                        label: item.label.clone(),
                        value: item.value.clone(),
                        target: item.target.clone(),
                        on_select,
                    }
                }
            })
            .collect();
        let can_reset = matrix_transform_inspector
            .departure_control(DepartureAction::Reset)
            .is_some_and(|control| !control.disabled);
        rows.extend(relations.departures.iter().enumerate().map(|(index, dep)| {
            let reset_available = can_reset && dep.actions.contains(&DepartureAction::Reset);
            rsx! {
                RelationLine {
                    key: "rel-dep-{index}",
                    label: dep.parameter.clone(),
                    value: dep.value.clone(),
                    action_label: reset_available.then(|| "Reset".to_owned()),
                    on_action: reset_available.then_some(on_reset_departure),
                }
            }
        }));
        let overflow = rows.split_off(rows.len().min(4));
        let visible_error = departure_error()
            .filter(|(owner, _)| *owner == relation_owner)
            .map(|(_, msg)| msg);
        rsx! {
            section { class: "od-panel-section",
                SectionHeading { title: "Placement & relations".to_owned() }
                RelationCard { {rows.into_iter()} }
                if !overflow.is_empty() {
                    DisclosureCard { title: format!("More relations ({})", overflow.len()), default_open: false,
                        RelationCard { {overflow.into_iter()} }
                    }
                }
                if let Some(message) = visible_error {
                    p { role: "alert", class: "text-xs text-destructive", "{message}" }
                }
            }
        }
    });

    let show_matrix_controls =
        bundle.outline_inspector.is_none() && ctx.component_inspector.is_none();
    let show_matrix_inspector = show_matrix_controls && matrix_inspector_active;
    let show_matrix_transform = show_matrix_controls && matrix_transform_inspector.is_active();
    let key_size_slot = ctx.key_size.projection.is_some().then(|| {
        rsx! { objects::KeySizeControls { state: ctx.key_size.clone() } }
    });
    let matrix_transform_el = show_matrix_transform.then(|| {
        rsx! {
            objects::MatrixTransformInspector {
                controller: matrix_transform_inspector.clone(),
                on_pick_splay_origin,
                on_pick_anchor,
                anchor_pick_pending,
                on_cancel_anchor_pick,
                on_navigate_anchor_part: on_open_relation_context,
                key_size_slot: if show_matrix_inspector { None } else { key_size_slot.clone() },
                relations_slot: inline_relations_slot,
            }
        }
    });

    let layout_group_summary: Option<Element> = selected_tree_context.as_ref().and_then(|sel| {
        let TreeContext::LayoutGroup {
            board_id,
            layout_ids,
        } = &sel.context
        else {
            return None;
        };
        let snapshot = model.accepted.as_ref()?;
        let document = store.resolved_document_or(snapshot);
        let layouts: Vec<_> = document
            .layouts
            .iter()
            .filter(|l| l.board_id == *board_id && layout_ids.contains(&l.id))
            .collect();
        if layouts.is_empty() {
            return None;
        }
        let heading = if layouts.len() == 1 {
            layouts[0].name.clone()
        } else {
            "Split half".to_owned()
        };
        let partner_name = layouts.iter().find_map(|active| {
            boardstudio_web_layout_core::mirror_links::partner_layout(&document.layouts, active)
                .map(|p| p.name.clone())
        });
        let matrix_rows: Vec<(String, String, String)> = layouts
            .iter()
            .flat_map(|l| l.matrix_ids.iter())
            .filter_map(|matrix_id| {
                let m = document.matrices.iter().find(|m| m.id == *matrix_id)?;
                let label = m
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("Matrix {}×{}", m.rows, m.columns));
                let meta = format!("{}×{} · {} keys", m.rows, m.columns, tree::matrix_key_count(m));
                Some((m.id.clone(), label, meta))
            })
            .collect();
        let part_rows: Vec<(String, String, String)> = layouts
            .iter()
            .flat_map(|l| l.part_ids.iter())
            .filter_map(|part_id| {
                let p = document.parts.iter().find(|p| p.id == *part_id)?;
                let label = if p.reference.is_empty() {
                    p.id.clone()
                } else {
                    p.reference.clone()
                };
                let def_name = document
                    .definitions
                    .iter()
                    .find(|d| d.id == p.definition_id)
                    .map(|d| d.name.clone())
                    .unwrap_or_default();
                Some((p.id.clone(), label, def_name))
            })
            .collect();
        let scope_for_select = sel.scope.clone();
        Some(rsx! {
            section { class: "od-panel-section",
                SectionHeading {
                    title: heading,
                    badge: if partner_name.is_some() { "Linked".to_owned() } else { format!("{} matrices", matrix_rows.len()) },
                    badge_tone: if partner_name.is_some() { StatusBadgeTone::Ready } else { StatusBadgeTone::Neutral },
                }
                if !matrix_rows.is_empty() {
                    div { class: "grid gap-0.5",
                        for (matrix_id, label, meta) in matrix_rows {
                            {
                                let scope_click = scope_for_select.clone();
                                let id_click = matrix_id.clone();
                                rsx! {
                                    button {
                                        key: "half-matrix-{matrix_id}",
                                        r#type: "button",
                                        class: "objects-tree-item",
                                        onclick: move |_| {
                                            on_select_context.call(tree_select_to_ui(TreeSelectRequest {
                                                scope: scope_click.clone(),
                                                context: TreeContext::Matrix { matrix_id: id_click.clone() },
                                                mode: SelectionMode::Replace,
                                                outline_action: None,
                                            }));
                                        },
                                        span { class: "objects-tree-label", "{label}" }
                                        span { class: "objects-tree-meta", "{meta}" }
                                    }
                                }
                            }
                        }
                    }
                }
                if !part_rows.is_empty() {
                    div { class: "grid gap-0.5",
                        for (part_id, label, meta) in part_rows {
                            {
                                let scope_click = scope_for_select.clone();
                                let id_click = part_id.clone();
                                rsx! {
                                    button {
                                        key: "half-part-{part_id}",
                                        r#type: "button",
                                        class: "objects-tree-item",
                                        onclick: move |_| {
                                            on_select_context.call(tree_select_to_ui(TreeSelectRequest {
                                                scope: scope_click.clone(),
                                                context: TreeContext::Component {
                                                    part_id: Some(id_click.clone()),
                                                    matrix_id: None,
                                                    row: None,
                                                    column: None,
                                                    assembly_id: None,
                                                },
                                                mode: SelectionMode::Replace,
                                                outline_action: None,
                                            }));
                                        },
                                        span { class: "objects-tree-label", "{label}" }
                                        span { class: "objects-tree-meta", "{meta}" }
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(partner) = partner_name {
                    RelationCard {
                        RelationLine {
                            label: "Mirror link".to_owned(),
                            value: format!("Linked to {partner}"),
                        }
                    }
                }
            }
        })
    });

    rsx! {
        SelectedKeysActions {}
        MatrixRelationshipEscape {
            target: observed_relationship_target,
            component_owner,
            on_escape: on_matrix_relationship_escape,
        }
        div { class: "od-panel-stack",
            if findings_return_available {
                if let Some(findings_nav) = findings_nav.clone() {
                    div { class: "mb-2 flex items-center gap-2 text-sm text-muted-foreground",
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
            if !crumbs.is_empty() {
                ScopeBreadcrumb {
                    aria_label: "Selection scope".to_owned(),
                    crumbs,
                    on_select: on_select_crumb,
                }
            }
            if let Some(outline) = bundle.outline_inspector.clone() {
                div { class: "-mx-4",
                    OutlineVersionInspector { outline }
                }
            } else if let Some(view) = ctx.component_inspector.clone() {
                inspector::LayoutComponentInspector {
                    view,
                    on_action: ctx.on_component_inspector_action,
                    on_browse_parts,
                }
            } else if show_matrix_inspector {
                objects::MatrixInspector {
                    matrix: bundle.matrix_inspector.clone(),
                    transform_slot: matrix_transform_el,
                    key_size_slot: key_size_slot.clone(),
                }
            } else if let Some(transform_el) = matrix_transform_el {
                {transform_el}
            } else if let Some(half_el) = layout_group_summary {
                {half_el}
            } else if ctx.board_inspector_projection.is_some() {
                board_inspector::BoardInspector {
                    state: ctx.board_inspector.clone(),
                    on_edit_outline: Some(on_edit_outline),
                }
            } else if ctx.show_position_inspector {
                boardstudio_web_ui_shared::position_inspector::PositionInspector {}
            }
            if !show_matrix_inspector && !show_matrix_transform {
                {key_size_slot}
            }
            if let Some(projection) = ctx.companion_placement.clone() {
                inspector::CompanionPlacementInspector {
                    projection,
                    on_apply: ctx.on_companion_placement_action,
                }
            }
        }
    }
}

#[component]
fn LayoutStructureRelationLine(
    label: String,
    value: String,
    target: Option<TreeContext>,
    on_select: EventHandler<TreeContext>,
) -> Element {
    let has_target = target.is_some();
    let select = use_callback(move |()| {
        if let Some(target) = target.clone() {
            on_select.call(target);
        }
    });
    rsx! {
        RelationLine {
            label,
            value,
            action_label: has_target.then(|| "Select".to_owned()),
            on_action: has_target.then_some(select),
        }
    }
}

#[component]
fn ActiveRelationEscape(escape: EventHandler<()>) -> Element {
    let mut input = use_context::<LayoutInput>();
    let latest = use_hook(|| Rc::new(std::cell::Cell::new(escape)));
    latest.set(escape);
    input.relation_escape.set(Some(escape));
    use_drop(move || {
        if *input.relation_escape.peek() == Some(latest.get()) {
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
    scene_bounds: &SceneBounds,
) -> LayoutView {
    let layout_state = bundle.layout_state;
    let runtime = store.runtime();
    let workspace = store.workspace;

    let board_inspector =
        board_inspector::use_board_inspector(runtime.clone(), adapter.selected_context, workspace);
    let key_size = use_key_size(runtime.clone(), adapter.selected_context, workspace);
    let lifetime = use_hook(|| Rc::new(LayoutComponentInspectorLifetime::default()));
    let selection_state = use_canvas_selection_state(
        store,
        snapshot,
        model,
        &snapshot.document,
        scope,
        owner,
        scene_bounds,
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
    let canvas_aria_label = if bundle.matrix_placement.placement.is_some()
        || bundle.matrix_placement.busy
    {
        "Matrix placement canvas. Move the pointer or use arrow keys; click or press Enter to place, Escape to cancel."
    } else {
        "Keyboard layout; drag components, hold Shift for range selection, hold Space and drag to pan, or use position controls"
    };

    let layout_assembly_3d = layout_state.assembly_3d();
    let layout_transform_tool = layout_state.transform_tool();
    let inspect_open = store.panels.inspector_open;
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
    let toolbar = use_command_toolbar_setup(
        store,
        adapter,
        panels,
        layout_state,
        bundle.tree_cell_anchor.clone(),
        owner,
        scene_bounds.accepted_canvas_source.clone(),
        snapshot,
        model,
        selected_tree_context.clone(),
        properties_available,
        Workspace::Layout,
    );
    let on_open_inspector = {
        let inspector_settings = panels.inspector;
        let mut objects_open = store.panels.objects_open;
        let mut inspect_open = inspect_open;
        use_callback(move |()| {
            pin_inspector_on_desktop(inspector_settings);
            objects_open.set(false);
            inspect_open.set(true);
        })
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
            if assembly_3d != layout_assembly_3d() {
                input.dispatch(CanvasEvent::ScopeChanged);
                if let Some(projection) = matrix_setup.projection.as_ref() {
                    matrix_setup.on_cancel.call(projection.owner.clone());
                }
            }
            layout_state.set_assembly_3d(assembly_3d);
        })
    };
    let board_part_ids: HashSet<_> = snapshot
        .document
        .boards
        .iter()
        .find(|board| board.id == model.active_board_id)
        .into_iter()
        .flat_map(|board| board.part_ids.iter().map(String::as_str))
        .collect();
    let matrix_ids: BTreeSet<_> = boardstudio_web_ui_model::tree::visible_matrices(
        &snapshot.document,
        &model.active_board_id,
        &board_part_ids,
    )
    .into_iter()
    .map(|matrix| matrix.id.clone())
    .collect();
    let on_selection_kind = toolbar.on_selection_kind;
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
            let Some(matrix_id) = objects::matrix_id_for_context(&selected.context) else {
                return;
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
        column_available: toolbar.column_available,
        row_available: toolbar.row_available,
        pointer_tools_visible: true,
        pointer_tools_available: selection_state.layout_transform_target.is_some(),
        active_tool: layout_transform_tool(),
        matrix_rotate_followed,
        on_selection_kind,
        on_show_properties: toolbar.on_show_properties,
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
        layout_align: toolbar.align,
        selection: selection_state,
        component_inspector,
        companion_placement,
        board_inspector_projection,
        show_position_inspector,
        canvas_aria_label,
        transform,
        on_view_mode,
        on_selection_kind,
        on_snap_intent: toolbar.on_snap_intent,
        on_open_inspector,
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

/// The canvas anchor readout behind a badge label: what the selection is
/// placed from, in the persistent bottom-left pill.
pub(crate) fn anchor_readout_text(label: &str) -> String {
    format!("Placed from {label}")
}

fn canvas_status_pills(
    document: &ProjectDoc,
    part_placement: &PartPlacementSession,
    layout_state: LayoutWorkspaceState,
    FieldPreview(field_preview): FieldPreview,
) -> Element {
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
    }
}

#[cfg(test)]
mod stage_chrome_tests {
    use super::*;
    use crate::ported_suite::open_runtime;
    use crate::workspace::input::use_layout_input;
    use crate::workspace::runtime_providers::use_layout_runtime_providers;
    use crate::workspace::scene::{Layout3dViewerInput, ProjectedStagePoint};
    use crate::workspace::test_support::switch_document;
    use boardstudio_web_ui_model::state::{Assembly3dMode, ResolvedAppearance};
    use boardstudio_web_ui_model::store::use_app_store_test_provider;
    use boardstudio_web_ui_shared::panels::use_workspace_panel_settings;

    #[derive(Clone)]
    struct InspectorSelection(Option<TreeContext>);

    fn layout_host() -> Element {
        use boardstudio_web_ui_shared::ui::toast::ToastProvider;
        rsx! { ToastProvider { ChromeFixture {} } }
    }

    #[component]
    fn ChromeFixture() -> Element {
        let (in_3d, projector_attached) = use_context::<(bool, bool)>();
        let mode = use_signal(|| in_3d);
        use_context_provider(|| Assembly3dMode(mode));
        let runtime = use_context::<Rc<crate::runtime::Runtime>>();
        let store = use_app_store_test_provider(runtime.clone());
        use_context_provider(|| store.panels);
        use_context_provider(|| store.layers);
        use_context_provider(|| boardstudio_web_ui_model::state::WorkspaceState(store.workspace));
        let camera_revision = use_signal(|| 0_u64);
        let canvas_css_size = use_callback(|()| Some((500.0, 300.0)));
        let render_viewer = use_callback(|viewer: Layout3dViewerInput| {
            rsx! {
                div { class: "viewport-3d-canvas-wrap",
                    canvas {}
                    {viewer.overlay}
                }
            }
        });
        use_hook(|| {
            if projector_attached {
                provide_context(Rc::new(Stage3dBridge {
                    project_points: Rc::new(|points| {
                        vec![
                            ProjectedStagePoint {
                                x: 120.0,
                                y: 160.0,
                                visible: true
                            };
                            points.len()
                        ]
                    }),
                    canvas_css_size,
                    camera_revision: Rc::new(move || *camera_revision.read()),
                    part_top_z: Rc::new(|_| Some(2.0)),
                    board_plane_z: 0.0,
                    point_on_plane_at_client: Rc::new(|x, y, z| Some([x as f32, y as f32, z])),
                    pick_at_client: Rc::new(|_, _| Some("part".into())),
                    render_viewer,
                }));
            }
        });
        let appearance = use_memo(|| "light");
        use_context_provider(|| ResolvedAppearance(appearance));
        let panels = use_workspace_panel_settings(store.panels);
        use_context_provider(|| panels);
        boardstudio_web_ui_shared::layer_dock::use_layer_dock_provider();
        boardstudio_web_parts::parts::use_assembly_action_provider();
        use_layout_input();
        let test_selection = try_use_context::<InspectorSelection>().unwrap_or_else(|| {
            InspectorSelection(Some(TreeContext::Component {
                part_id: Some("part".into()),
                matrix_id: None,
                row: None,
                column: None,
                assembly_id: None,
            }))
        });
        let context = use_signal(|| {
            runtime
                .scope()
                .zip(test_selection.0)
                .map(|(scope, context)| objects::ScopedTreeContext { scope, context })
        });
        let anchor = use_signal(|| None::<Scope>);
        use_context_provider(|| SelectionAdapter::new(context, anchor));
        use_layout_runtime_providers();
        let on_browse_parts = use_callback(|()| {});
        rsx! { LayoutWorkspace { on_browse_parts: Some(on_browse_parts) } }
    }

    #[test]
    fn key_size_controls_mount_once_for_matrix_scopes_and_multi_key_selection() {
        use crate::ported_suite::key_selection_actions_tests::open_cross_matrix_selection;
        use dioxus::core::{AttributeValue, Mutation};

        let matrix_id = "matrix".to_owned();
        for selected in [
            Some(TreeContext::Row {
                matrix_id: matrix_id.clone(),
                row: 0,
            }),
            Some(TreeContext::Column {
                matrix_id: matrix_id.clone(),
                column: 0,
            }),
            Some(TreeContext::Matrix { matrix_id }),
            Some(TreeContext::Component {
                part_id: Some("matrix/matrix/r0c0".into()),
                matrix_id: None,
                row: None,
                column: None,
                assembly_id: None,
            }),
            None,
        ] {
            let runtime = open_cross_matrix_selection();
            let mut dom = VirtualDom::new(layout_host);
            dom.provide_root_context(runtime);
            dom.provide_root_context((false, false));
            dom.provide_root_context(InspectorSelection(selected.clone()));
            let edits = dom.rebuild_to_vec().edits;
            let labels = edits.iter().filter(|edit| matches!(edit,
                Mutation::SetAttribute { name: "aria-label", value: AttributeValue::Text(value), .. }
                    if value == "Key width"
            )).count();
            assert_eq!(labels, 1, "key-size width controls for {selected:?}");
        }
    }

    #[test]
    fn layout_toolbar_layers_and_anchor_dock_render_in_both_stage_modes() {
        for (in_3d, projector_attached) in [(false, false), (true, false), (true, true)] {
            let runtime = open_runtime(switch_document("stage-chrome", "Stage chrome", &["part"]));
            let _ =
                runtime.select_parts(vec!["part".to_owned()], Vec::new(), SelectionMode::Replace);
            let mut dom = VirtualDom::new(layout_host);
            dom.provide_root_context(runtime);
            dom.provide_root_context((in_3d, projector_attached));
            let rendered = format!("{:?}", dom.rebuild_to_vec());
            for id in [
                "m1-layout-add-trigger",
                "m1-layout-select-trigger",
                "m1-layout-align-trigger",
                "m1-layout-transform-trigger",
                "m1-layout-snap-trigger",
                "m1-layout-view-trigger",
                "Anchor: SW1 origin",
            ] {
                assert!(
                    rendered.contains(id),
                    "missing {id} with assembly_3d={in_3d}"
                );
            }
            assert_eq!(
                rendered.contains("left:112px;top:128px"),
                projector_attached
            );
        }
    }
}
