//! Layout vertical-slice workspace root, Objects dock, Inspector, toolbar, and status footer.

use crate::board_inspector;
use crate::canvas_interaction::{CanvasEvent, CanvasMode};
use crate::companion_placement::companion_placement_projection;
use crate::component_dispatch;
use crate::component_inspector::layout_component_inspector_projection;
use crate::inspector::{
    CompanionPlacementAction, LayoutComponentInspectorAction, LayoutComponentInspectorLifetime,
};
use crate::matrix_transform_operation::MatrixTransformFields;
use crate::objects::close_layout_command_menu;
use crate::objects::{
    self, LayoutCommandMenu, LayoutToolbarConfig, LayoutTransformActions, LayoutWorkspaceState,
    TreeContext, TreeSelectRequest, use_existing_half, use_key_size,
};
use crate::part_placement::PartPlacementSession;
use crate::workspace::canvas_adapter::{
    CanvasAdapter, CanvasPointerInput, CanvasSurface, PlacementSessions, build_canvas_pointer,
    use_canvas_surface,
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
    LayoutDeleteState, layout_owner_is_current, tree_select_to_ui, use_command_toolbar_setup,
    use_layout_delete_action,
};
use boardstudio_application::{
    AcceptedSnapshot, ReadModel, Scope, SelectionMode, interactions::SnapGuide,
};
use boardstudio_model::model::{ProjectDoc, Vec2};
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    selection::{self, SelectionAdapter},
    state::{FieldPreview, LayoutOwnerIdentity},
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_navigation::CanvasNavigationState,
    canvas_surface::{SceneBounds, WorkspaceCanvasInput, use_workspace_canvas},
    panels::{PanelSide, WorkspacePanelTabs, select_panel},
    workbench_actions::WorkbenchActions,
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
use dioxus::prelude::*;
use std::{
    collections::{BTreeSet, HashSet},
    rc::Rc,
};

use super::{
    board_panel::LayoutBoardPanel,
    inspector_panel::{LayoutInspector, LayoutInspectorData},
};

pub use super::types::LayoutView;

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
    let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:layout_mount");
    let store = use_app_store();
    let _ = store.selection.read();
    let _ = store.display_preview.read();
    let session_snap_guide = store.snap_guide.read().clone();

    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let placing_part = bundle.part_placement.projection.is_some();
    let placement_snap_guide = placing_part
        .then(|| store.placement_snap_guide.read().clone())
        .flatten();
    let active_snap_guide = session_snap_guide.or(placement_snap_guide);
    let mut placement_snap_guide_sig = store.placement_snap_guide;
    use_effect(use_reactive((&placing_part,), move |(placing,)| {
        if !placing && placement_snap_guide_sig.peek().is_some() {
            placement_snap_guide_sig.set(None);
        }
    }));
    // Subscribe to camera only when a camera-dependent interactive overlay
    // (outline editor, part placement, matrix transform, or live snap guide)
    // is mounted; otherwise LayoutSvgViewport and the projected rail overlay
    // track zoom/pan in narrow child scopes with zero workspace re-renders.
    let needs_overlay_camera = bundle.outline_inspector.is_some()
        || placing_part
        || bundle.matrix_transform_inspector.is_active()
        || active_snap_guide.is_some();
    if needs_overlay_camera {
        let _ = store.camera.read();
    }
    let adapter = use_context::<SelectionAdapter>();
    let canvas_navigation = use_context::<CanvasNavigationState>();
    let layout_state = bundle.layout_state;
    let runtime = store.runtime();

    use_drop(move || {
        layout_state.on_leave_layout();
        if placement_snap_guide_sig.peek().is_some() {
            placement_snap_guide_sig.set(None);
        }
    });

    let boardstudio_web_ui_model::store::WorkspaceFrame {
        model,
        document,
        scene,
        owner,
    } = store.workspace_frame(&snapshot, Workspace::Layout);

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

    let ctx = use_layout_view(LayoutViewInputs {
        store,
        bundle: &bundle,
        adapter: &adapter,
        snapshot: &snapshot,
        model: &model,
        scope: &render_scope,
        owner: &owner,
        scene_bounds: &canvas_out.scene_bounds,
    });

    let visible = board_visible_parts(&document, &model.active_board_id);
    let visible_ids: Vec<String> = visible.iter().map(|part| part.id.clone()).collect();
    let interaction_version = use_signal(|| 0_u64);
    let pointer = build_canvas_pointer(CanvasPointerInput {
        scope: render_scope.clone(),
        owner: owner.clone(),
        visible_ids: visible_ids.clone(),
        svg: canvas_out.svg.clone(),
        bounds: canvas_out.scene_bounds.canvas_bounds(),
        tree_cell_anchor: bundle.tree_cell_anchor.clone(),
        transform_inspector: bundle.matrix_transform_inspector.clone(),
        layout_target: Some(bundle.layout_target),
    });

    let outline_editing = bundle.outline_inspector.as_ref().is_some_and(|d| {
        (d.session.ui.editing_points)() || (d.session.ui.drawing_operation)().is_some()
    });
    let mut live_delete = use_hook(|| CopyValue::new((ctx.delete.clone(), outline_editing)));
    live_delete.set((ctx.delete.clone(), outline_editing));
    let (keyboard, key_up) = build_layout_keyboard_handlers(LayoutKeyboardContext {
        input: bundle.input,
        mirrored_pair: bundle.mirrored_pair.clone(),
        placement: bundle.part_placement.clone(),
        matrix_placement: bundle.matrix_placement.clone(),
        layout_state,
        live_delete,
        placement_snap_guide: store.placement_snap_guide,
    });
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
                layout_target: Some(bundle.layout_target),
                range_ids: Rc::new(visible_ids),
                placement_snap_guide: store.placement_snap_guide,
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
            delete_action: ctx.delete.label.map(|label| objects::RailDeleteAction {
                label,
                enabled: ctx.delete.enabled,
                on_delete: ctx.delete.on_delete,
            }),
            canvas_aria_label: ctx.canvas_aria_label,
            visible: &visible,
            snap_guide: active_snap_guide.as_ref(),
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

    let layout_dock = objects::render_layout_tool_dock(LayoutToolbarConfig {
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
        view_controls: Some(rsx! {
            LayoutViewControls {
                is_3d: assembly_3d,
                on_view_mode: ctx.on_view_mode,
                on_fit_board: canvas_out.dock_state.actions().fit_board,
                handles: layout_state.transform_handles(),
            }
        }),
        delete: ctx.delete.label.map(|label| objects::LayoutToolbarDelete {
            label,
            enabled: ctx.delete.enabled,
            on_delete: ctx.delete.on_delete,
        }),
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
            tool_dock: Some(layout_dock),
            canvas,
            canvas_overlay: Some(canvas_overlay),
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
    use boardstudio_web_ui_shared::tool_dock::{DockIcon, DockMenuItem};

    rsx! {
        DockMenuItem {
            label: "Matrix".to_owned(),
            icon: Some(DockIcon::Grid),
            disabled: !can_add_matrix,
            onclick: move |_| {
                close_layout_command_menu(open_menu);
                on_add_matrix.call(());
            },
        }
        DockMenuItem {
            label: "Mirror half".to_owned(),
            icon: Some(DockIcon::Mirror),
            disabled: !can_mirror_half,
            title: (!can_mirror_half).then_some("No unpaired layouts available to mirror"),
            onclick: move |_| {
                close_layout_command_menu(open_menu);
                on_mirror_half.call(());
            },
        }
        DockMenuItem {
            label: "Part…".to_owned(),
            icon: Some(DockIcon::Part),
            disabled: on_browse_parts.is_none(),
            onclick: move |_| {
                close_layout_command_menu(open_menu);
                if let Some(browse) = on_browse_parts {
                    browse.call(());
                }
            },
        }
        DockMenuItem {
            label: "Outline…".to_owned(),
            icon: Some(DockIcon::Outline),
            onclick: move |_| {
                close_layout_command_menu(open_menu);
                on_open_outline.call(());
            },
        }
    }
}

#[component]
fn LayoutViewControls(
    is_3d: bool,
    on_view_mode: EventHandler<bool>,
    on_fit_board: EventHandler<()>,
    mut handles: Signal<bool>,
) -> Element {
    use boardstudio_web_ui_shared::tool_dock::{DockIcon, DockMenuItem};
    use boardstudio_web_ui_shared::viewport_3d::Viewport3dControlBridge;

    let layers = use_app_store().layers;
    let mut hidden = layers.hidden;
    let mut footprints = layers.footprints;
    let handles_visible = handles();
    let bridge_3d = try_use_context::<Viewport3dControlBridge>();
    let fit_disabled = is_3d
        && !bridge_3d
            .as_ref()
            .is_some_and(Viewport3dControlBridge::is_active);
    rsx! {
        DockMenuItem {
            label: "2D".to_owned(),
            icon: Some(DockIcon::Grid),
            checked: Some(!is_3d),
            onclick: move |_| on_view_mode.call(false),
        }
        DockMenuItem {
            label: "3D".to_owned(),
            icon: Some(DockIcon::Cube),
            checked: Some(is_3d),
            onclick: move |_| on_view_mode.call(true),
        }
        DockMenuItem {
            label: "Fit board".to_owned(),
            icon: Some(DockIcon::Target),
            disabled: fit_disabled,
            onclick: move |_| {
                if is_3d {
                    if let Some(bridge) = &bridge_3d {
                        let _ = bridge.fit();
                    }
                } else {
                    on_fit_board.call(());
                }
            },
        }
        for (layer, icon) in [
            ("Keys", DockIcon::Key),
            ("Components", DockIcon::Part),
            ("Keycaps", DockIcon::Keycap),
            ("Footprints", DockIcon::Layers),
            ("Board", DockIcon::Board),
        ] {
            {
                let visible = !hidden.read().contains(layer)
                    && (layer != "Footprints" || footprints());
                rsx! {
                    DockMenuItem {
                        key: "{layer}",
                        label: layer.to_owned(),
                        icon: Some(icon),
                        checked: Some(visible),
                        keep_open: true,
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
                    }
                }
            }
        }
        DockMenuItem {
            label: "Canvas handles".to_owned(),
            icon: Some(DockIcon::Layers),
            checked: Some(handles_visible),
            keep_open: true,
            onclick: move |_| handles.set(!handles_visible),
        }
    }
}

struct LayoutViewInputs<'a> {
    store: AppStore,
    bundle: &'a LayoutRuntimeBundle,
    adapter: &'a SelectionAdapter,
    snapshot: &'a AcceptedSnapshot,
    model: &'a Rc<ReadModel>,
    scope: &'a Scope,
    owner: &'a LayoutOwnerIdentity,
    scene_bounds: &'a SceneBounds,
}

fn use_layout_view(input: LayoutViewInputs<'_>) -> LayoutView {
    let LayoutViewInputs {
        store,
        bundle,
        adapter,
        snapshot,
        model,
        scope,
        owner,
        scene_bounds,
    } = input;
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
    let panels = store.panels;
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
    let toolbar = use_command_toolbar_setup(super::selection_handlers::CommandToolbarInputs {
        store,
        adapter,
        layout_state,
        tree_cell_anchor: bundle.tree_cell_anchor.clone(),
        owner,
        accepted_source: scene_bounds.accepted_canvas_source.clone(),
        snapshot,
        model,
        selected_tree_context: selected_tree_context.clone(),
        properties_available,
        expected_workspace: Workspace::Layout,
    });
    let delete = use_layout_delete_action(
        store,
        adapter,
        layout_state,
        model,
        selected_tree_context.as_ref(),
        Workspace::Layout,
    );
    let on_open_inspector = {
        use_callback(move |()| {
            select_panel(panels, Some(PanelSide::Inspector));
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
                (workspace, panels),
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
        delete,
        on_view_mode,
        on_selection_kind,
        on_snap_intent: toolbar.on_snap_intent,
        on_open_inspector,
        on_component_inspector_action,
        on_companion_placement_action,
    }
}

struct LayoutKeyboardContext {
    input: LayoutInput,
    mirrored_pair: objects::MirroredPairSession,
    placement: PartPlacementSession,
    matrix_placement: objects::MatrixPlacementSession,
    layout_state: LayoutWorkspaceState,
    live_delete: CopyValue<(LayoutDeleteState, bool)>,
    placement_snap_guide: Signal<Option<SnapGuide>>,
}

fn canvas_has_delete_focus(event: &KeyboardEvent) -> bool {
    use boardstudio_web_ui_shared::dom;
    if dom::query(
        "[data-state='open'] [aria-modal='true'], [aria-modal='true'][data-state='open'], dialog[open]",
    )
    .is_some()
    {
        return false;
    }
    dom::event_target(event).is_none_or(|element| {
        dom::closest(&element, "[aria-modal='true'], dialog[open]").is_none()
            && (dom::closest(
                &element,
                "svg[role='group'], #stage-2d, #stage-3d, .workspace-stage .stage-body",
            )
            .is_some()
                || dom::id(&element) == "m1-workbench"
                || dom::tag_name(&element) == "BODY")
    })
}

fn build_layout_keyboard_handlers(
    kbd: LayoutKeyboardContext,
) -> (
    impl FnMut(KeyboardEvent) + Clone + 'static,
    impl FnMut(KeyboardEvent) + Clone + 'static,
) {
    let input = kbd.input;
    let mirrored_pair = kbd.mirrored_pair;
    let placement = kbd.placement;
    let matrix_placement = kbd.matrix_placement;
    let mut transform_tool = kbd.layout_state.transform_tool();
    let snap_settings = kbd.layout_state.snap_settings();
    let pending_splay = kbd.layout_state.pending_splay_origin_pick();
    let pending_anchor = kbd.layout_state.pending_anchor_pick();
    let live_delete = kbd.live_delete;
    let mut placement_snap_guide = kbd.placement_snap_guide;
    let interaction = input.interaction();
    let keyboard = move |event: KeyboardEvent| {
        let key = event.key();
        if matches!(key, Key::Delete | Key::Backspace) {
            let (delete, outline_editing) = live_delete.read().clone();
            if interaction.current().is_none()
                && !outline_editing
                && pending_splay.peek().is_none()
                && pending_anchor.peek().is_none()
                && delete.label.is_some()
                && delete.enabled
                && canvas_has_delete_focus(&event)
            {
                event.prevent_default();
                delete.on_delete.call(());
            }
            return;
        }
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
                    if placement_snap_guide.peek().is_some() {
                        placement_snap_guide.set(None);
                    }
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
#[cfg(test)]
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
                class: "pointer-events-none absolute right-[17px] bottom-[62px] flex items-center gap-2 rounded-sm border border-border bg-card px-[9px] py-[7px] text-[0.625rem] text-muted-foreground shadow-[0_4px_14px_#24373312]",
                role: "status",
                {format!("Place {}", boardstudio_web_ui_model::parts_state::placement_label(&placement.pending.definition))}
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
                class: "pointer-events-none absolute right-[17px] bottom-[62px] flex items-center gap-2 rounded-sm border border-border bg-card px-[9px] py-[7px] text-[0.625rem] text-muted-foreground shadow-[0_4px_14px_#24373312]",
                role: "status",
                "Pick splay origin · Click the canvas · Esc cancels"
            }
        }
        if (layout_state.pending_anchor_pick())().is_some() {
            div {
                class: "pointer-events-none absolute right-[17px] bottom-[62px] flex items-center gap-2 rounded border border-border bg-card px-2 py-1.5 text-[0.625rem] text-muted-foreground shadow-sm",
                role: "status",
                "Pick anchor key · Click a key · Esc cancels"
            }
        }
        if let Some(state) = field_preview() {
            div {
                class: "pointer-events-none absolute right-[17px] bottom-[62px] flex items-center gap-2 rounded border border-border bg-card px-2 py-1.5 text-[0.625rem] font-semibold text-warning shadow-sm",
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

    #[derive(Clone)]
    struct InspectorSelection(Option<TreeContext>);

    #[derive(Clone, Copy)]
    struct FixtureHandleState {
        store: boardstudio_web_ui_model::store::AppStore,
        mode: Signal<bool>,
        layout_input: LayoutInput,
    }

    #[derive(Clone, Default)]
    struct FixtureHandles(std::rc::Rc<std::cell::RefCell<Option<FixtureHandleState>>>);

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
        let layout_input = use_layout_input();
        if let Some(handles) = try_use_context::<FixtureHandles>() {
            *handles.0.borrow_mut() = Some(FixtureHandleState {
                store,
                mode,
                layout_input,
            });
        }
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
        boardstudio_web_ui_shared::layer_dock::use_layer_dock_provider();
        boardstudio_web_ui_model::parts_state::use_assembly_action_provider();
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

    fn component_scope(
        dom: &VirtualDom,
        node: &dioxus::core::VNode,
        name: &str,
    ) -> Option<dioxus::core::ScopeId> {
        use dioxus::core::DynamicNode;
        node.dynamic_nodes
            .iter()
            .enumerate()
            .find_map(|(index, child)| match child {
                DynamicNode::Component(child) => {
                    let scope = child.mounted_scope(index, node, dom)?;
                    if child.name.rsplit("::").next() == Some(name) {
                        Some(scope.id())
                    } else {
                        component_scope(dom, scope.root_node(), name)
                    }
                }
                DynamicNode::Fragment(nodes) => nodes
                    .iter()
                    .find_map(|node| component_scope(dom, node, name)),
                _ => None,
            })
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
            for label in [
                "Layout tools",
                "Add",
                "Selection mode",
                "Align",
                "Snap",
                "View",
            ] {
                assert!(
                    rendered.contains(label),
                    "missing {label} with assembly_3d={in_3d}"
                );
            }
            let dock = component_scope(&dom, dom.base_scope().root_node(), "ToolDock")
                .expect("Layout toolbar mounts ToolDock");
            let mut open_menu = dom
                .runtime()
                .consume_context::<boardstudio_web_ui_shared::tool_dock::ToolDockContext>(dock)
                .expect("ToolDock exposes open_menu")
                .open_menu;
            open_menu.set(Some("view"));
            let mut view_rendered = String::new();
            for _ in 0..16 {
                view_rendered.push_str(&format!("{:?}", dom.render_immediate_to_vec()));
                if view_rendered.contains("Fit board") {
                    break;
                }
                let mut work = std::pin::pin!(dom.wait_for_work());
                let _ = std::future::Future::poll(
                    work.as_mut(),
                    &mut std::task::Context::from_waker(std::task::Waker::noop()),
                );
            }
            for label in ["2D", "3D", "Fit board"] {
                assert!(
                    view_rendered.contains(label),
                    "missing {label} in View menu with assembly_3d={in_3d}: {view_rendered}"
                );
            }
            // The inline rail overlay (and its projector-driven `left/top`
            // positioning) is gone; the dock floats from its own edge state.
            assert!(!rendered.contains("handle-rail"));
            let _ = projector_attached;
        }
    }

    #[test]
    fn toggling_panels_active_flips_data_panel_open_and_renders_panels() {
        use boardstudio_web_ui_model::state::PanelSide;
        use dioxus::core::{AttributeValue, Mutation};

        let runtime = open_runtime(switch_document("panel-toggle", "Panel toggle", &["part"]));
        let _ = runtime.select_parts(vec!["part".to_owned()], Vec::new(), SelectionMode::Replace);
        let handles = FixtureHandles::default();
        let mut dom = VirtualDom::new(layout_host);
        dom.provide_root_context(runtime);
        dom.provide_root_context((false, false));
        dom.provide_root_context(handles.clone());
        let initial = dom.rebuild_to_vec();
        assert!(initial.edits.iter().any(|edit| matches!(
            edit,
            Mutation::SetAttribute {
                name: "data-panel-open",
                value: AttributeValue::Bool(true),
                ..
            }
        )));

        let state = handles.0.borrow().expect("fixture handles captured");
        let mut panels = state.store.panels.active;

        panels.set(None);
        let closed_edits = dom.render_immediate_to_vec();
        assert!(closed_edits.edits.iter().any(|edit| matches!(
            edit,
            Mutation::SetAttribute {
                name: "data-panel-open",
                value: AttributeValue::Bool(false),
                ..
            }
        )));

        panels.set(Some(PanelSide::Objects));
        let objects_edits = dom.render_immediate_to_vec();
        assert!(objects_edits.edits.iter().any(|edit| matches!(
            edit,
            Mutation::SetAttribute {
                name: "data-panel-open",
                value: AttributeValue::Bool(true),
                ..
            }
        )));

        panels.set(None);
        let _ = dom.render_immediate_to_vec();
        panels.set(Some(PanelSide::Inspector));
        let inspector_edits = dom.render_immediate_to_vec();
        assert!(inspector_edits.edits.iter().any(|edit| matches!(
            edit,
            Mutation::SetAttribute {
                name: "data-panel-open",
                value: AttributeValue::Bool(true),
                ..
            }
        )));
    }

    #[test]
    fn toggling_footprints_in_3d_and_returning_to_2d_renders_footprints() {
        let runtime = open_runtime(switch_document("fp-toggle", "Footprint toggle", &["part"]));
        let handles = FixtureHandles::default();
        let mut dom = VirtualDom::new(layout_host);
        dom.provide_root_context(runtime);
        dom.provide_root_context((true, false));
        dom.provide_root_context(handles.clone());
        let _ = dom.rebuild_to_vec();

        let state = handles.0.borrow().expect("fixture handles captured");
        let mut footprints = state.store.layers.footprints;
        let mut mode = state.mode;
        footprints.set(false);
        let _ = dom.render_immediate_to_vec();

        // Toggle footprints on while in 3D, then return to 2D.
        footprints.set(true);
        let _ = dom.render_immediate_to_vec();
        mode.set(false);
        let back_to_2d = format!("{:?}", dom.render_immediate_to_vec());
        assert!(
            back_to_2d.contains("layout-fp-0"),
            "expected footprint symbol in 2D after toggling in 3D: {back_to_2d}"
        );

        // Toggling footprints off and back on in 2D also updates rendered footprints.
        footprints.set(false);
        let _ = dom.render_immediate_to_vec();
        footprints.set(true);
        let reenabled = format!("{:?}", dom.render_immediate_to_vec());
        assert!(reenabled.contains("layout-fp-0"));
    }

    struct TestKey {
        key: Key,
        code: Code,
    }

    impl dioxus::prelude::dioxus_elements::ModifiersInteraction for TestKey {
        fn modifiers(&self) -> Modifiers {
            Modifiers::empty()
        }
    }

    impl HasKeyboardData for TestKey {
        fn key(&self) -> Key {
            self.key.clone()
        }

        fn code(&self) -> Code {
            self.code
        }

        fn location(&self) -> Location {
            Location::Standard
        }

        fn is_auto_repeating(&self) -> bool {
            false
        }

        fn is_composing(&self) -> bool {
            false
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    fn test_key_event(key: Key, code: Code) -> KeyboardEvent {
        Event::new(Rc::new(KeyboardData::from(TestKey { key, code })), true)
    }

    fn gasket_tab_document() -> ProjectDoc {
        use boardstudio_model::model::{
            Part, PartDefinition, PartGenerator, PartKind, Pose2, Side,
        };
        let mut doc = switch_document("gasket-delete", "Gasket delete", &["part"]);
        doc.definitions.push(PartDefinition {
            id: "generator:boardstudio/gasket_tab".into(),
            name: "Gasket Tab".into(),
            kind: PartKind::Utility,
            hardware_profile: None,
            input_profile: None,
            keycap: None,
            envelope_source: None,
            kicad_source: None,
            terminals: Default::default(),
            matrix_terminals: None,
            envelope_notice: None,
            courtyard: vec![],
            pads: vec![],
            models: None,
            generator: Some(PartGenerator {
                source: "boardstudio/gasket_tab".into(),
                version: "1.0.0".into(),
                parameters: Default::default(),
            }),
            mechanical_profile: None,
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
        });
        doc.parts.push(Part {
            id: "gasket-tab-1".into(),
            definition_id: "generator:boardstudio/gasket_tab".into(),
            reference: "GT1".into(),
            pose: Pose2 {
                at: Vec2 { x: 10.0, y: 0.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            anchor: None,
            locked: None,
            keycap: None,
            outline: None,
            properties: None,
            generator_parameters: None,
        });
        doc.boards[0].part_ids.push("gasket-tab-1".into());
        doc
    }

    #[test]
    fn gasket_tab_delete_exposed_in_dock_and_keyboard_and_is_undoable() {
        let runtime = open_runtime(gasket_tab_document());
        let _ = runtime.select_parts(
            vec!["gasket-tab-1".to_owned()],
            Vec::new(),
            SelectionMode::Replace,
        );
        let handles = FixtureHandles::default();
        let mut dom = VirtualDom::new(layout_host);
        dom.provide_root_context(runtime.clone());
        dom.provide_root_context((true, true));
        dom.provide_root_context(InspectorSelection(Some(TreeContext::Component {
            part_id: Some("gasket-tab-1".into()),
            matrix_id: None,
            row: None,
            column: None,
            assembly_id: None,
        })));
        dom.provide_root_context(handles.clone());
        let rendered = format!("{:?}", dom.rebuild_to_vec());
        assert!(
            rendered.contains("Delete part"),
            "expected Delete button in the dock for the selected gasket tab"
        );
        assert!(
            !rendered.contains("handle-rail"),
            "inline handle rail is gone; the dock owns delete actions"
        );

        let state = handles.0.borrow().expect("fixture handles captured");
        state
            .layout_input
            .keydown(&test_key_event(Key::Delete, Code::Delete), true, true);
        let after_delete = runtime
            .model()
            .accepted
            .expect("accepted snapshot after delete");
        assert!(
            !after_delete
                .document
                .parts
                .iter()
                .any(|part| part.id == "gasket-tab-1"),
            "Delete shortcut should delete selected gasket tab"
        );

        runtime.undo().expect("undo gasket tab delete");
        let after_undo = runtime
            .model()
            .accepted
            .expect("accepted snapshot after undo");
        assert!(
            after_undo
                .document
                .parts
                .iter()
                .any(|part| part.id == "gasket-tab-1"),
            "Undo should restore deleted gasket tab"
        );

        let _ = runtime.select_parts(
            vec!["gasket-tab-1".to_owned()],
            Vec::new(),
            SelectionMode::Replace,
        );
        let _ = dom.render_immediate_to_vec();
        state
            .layout_input
            .keydown(&test_key_event(Key::Backspace, Code::Backspace), true, true);
        let after_backspace = runtime
            .model()
            .accepted
            .expect("accepted snapshot after backspace");
        assert!(
            !after_backspace
                .document
                .parts
                .iter()
                .any(|part| part.id == "gasket-tab-1"),
            "Backspace shortcut should delete selected gasket tab"
        );
    }

    #[test]
    fn non_deletable_board_selection_hides_delete_triggers() {
        let runtime = open_runtime(switch_document("board-sel", "Board selection", &["part"]));
        let mut dom = VirtualDom::new(layout_host);
        dom.provide_root_context(runtime);
        dom.provide_root_context((true, true));
        dom.provide_root_context(InspectorSelection(Some(TreeContext::Board {
            board_id: "board".into(),
        })));
        let rendered = format!("{:?}", dom.rebuild_to_vec());
        assert!(!rendered.contains("(Delete / Backspace)"));
    }

    #[test]
    fn dock_renders_all_transform_tools_for_anchored_part_and_matrix() {
        use boardstudio_model::model::{Follow, Matrix, PartAnchor};
        let mut doc = switch_document("rail-tools", "Rail tools", &["matrix/grid/r0c0", "mcu"]);
        let mut grid: Matrix = serde_json::from_value(serde_json::json!({
            "id": "grid", "rows": 1, "columns": 2,
            "pitch": {"x": 19.05, "y": 19.05}, "origin": {"x": 0.0, "y": 0.0},
            "definitionId": "switch", "partIds": ["matrix/grid/r0c0", "matrix/grid/r0c1"],
            "boardId": "board",
            "cells": [
                {"row": 0, "column": 0, "enabled": true, "definitionId": "switch", "assemblies": []},
                {"row": 0, "column": 1, "enabled": true, "definitionId": "switch", "assemblies": []}
            ]
        }))
        .expect("matrix fixture");
        grid.anchor = None;
        doc.matrices.push(grid);
        let mut r0c1 = doc.parts[0].clone();
        r0c1.id = "matrix/grid/r0c1".into();
        r0c1.reference = "SW2".into();
        doc.parts.push(r0c1);
        doc.boards[0].part_ids.push("matrix/grid/r0c1".into());
        doc.parts[1].anchor = Some(PartAnchor {
            matrix_id: "grid".into(),
            row: 0,
            column: 1,
            offset: Vec2::default(),
            rotation: 0.0,
            spread: 0.0,
            stagger: 0.0,
            splay: 0.0,
            follow: Follow::default(),
            edge: None,
        });

        let runtime = open_runtime(doc);
        let _ = runtime.select_parts(vec!["mcu".to_owned()], Vec::new(), SelectionMode::Replace);
        let mut dom = VirtualDom::new(layout_host);
        dom.provide_root_context(runtime.clone());
        dom.provide_root_context((true, true));
        dom.provide_root_context(InspectorSelection(Some(TreeContext::Component {
            part_id: Some("mcu".into()),
            matrix_id: None,
            row: None,
            column: None,
            assembly_id: None,
        })));
        let part_rendered = format!("{:?}", dom.rebuild_to_vec());
        for expected in ["Layout tools", "Selection mode", "Snap", "Delete part"] {
            assert!(part_rendered.contains(expected), "missing {expected}");
        }
        assert!(!part_rendered.contains("handle-rail"));

        let _ = runtime.select_parts(
            vec!["matrix/grid/r0c0".to_owned(), "matrix/grid/r0c1".to_owned()],
            Vec::new(),
            SelectionMode::Replace,
        );
        let mut matrix_dom = VirtualDom::new(layout_host);
        matrix_dom.provide_root_context(runtime);
        matrix_dom.provide_root_context((true, true));
        matrix_dom.provide_root_context(InspectorSelection(Some(TreeContext::Matrix {
            matrix_id: "grid".into(),
        })));
        let matrix_rendered = format!("{:?}", matrix_dom.rebuild_to_vec());
        for expected in ["Layout tools", "Selection mode", "Snap", "Delete matrix"] {
            assert!(
                matrix_rendered.contains(expected),
                "missing {expected} on matrix dock"
            );
        }
        assert!(!matrix_rendered.contains("handle-rail"));
    }

    #[test]
    fn placement_and_relations_renders_unified_panel_accordion_without_nested_disclosure() {
        use boardstudio_model::model::Matrix;
        let mut doc = switch_document("rel-acc", "Relations accordion", &["matrix/grid/r0c0"]);
        let grid: Matrix = serde_json::from_value(serde_json::json!({
            "id": "grid", "rows": 2, "columns": 2,
            "pitch": {"x": 19.05, "y": 19.05}, "origin": {"x": 0.0, "y": 0.0},
            "definitionId": "switch",
            "partIds": ["matrix/grid/r0c0", "matrix/grid/r0c1", "matrix/grid/r1c0", "matrix/grid/r1c1"],
            "boardId": "board",
            "columnLayout": [
                {"offset": {"x": 0.0, "y": 0.0}, "stagger": 0.0, "splay": 0.0},
                {"offset": {"x": 1.0, "y": 2.0}, "stagger": 3.0, "spread": 20.0, "splay": 5.0}
            ],
            "cells": []
        }))
        .expect("matrix fixture");
        for (id, ref_name) in [
            ("matrix/grid/r0c1", "SW2"),
            ("matrix/grid/r1c0", "SW3"),
            ("matrix/grid/r1c1", "SW4"),
        ] {
            let mut p = doc.parts[0].clone();
            p.id = id.into();
            p.reference = ref_name.into();
            doc.parts.push(p);
            doc.boards[0].part_ids.push(id.into());
        }
        doc.matrices.push(grid);
        let runtime = open_runtime(doc);
        let _ = runtime.select_parts(
            vec!["matrix/grid/r0c1".to_owned(), "matrix/grid/r1c1".to_owned()],
            Vec::new(),
            SelectionMode::Replace,
        );
        let mut dom = VirtualDom::new(layout_host);
        dom.provide_root_context(runtime);
        dom.provide_root_context((false, false));
        dom.provide_root_context(InspectorSelection(Some(TreeContext::Column {
            matrix_id: "grid".into(),
            column: 1,
        })));
        let mutations = dom.rebuild_to_vec();
        let rendered = format!("{mutations:?}");
        let has_accordion = mutations.edits.iter().any(|edit| {
            matches!(
                edit,
                dioxus::core::Mutation::SetAttribute {
                    name: "aria-label",
                    value: dioxus::core::AttributeValue::Text(label),
                    ..
                } if label == "Placement & relations"
            )
        });
        assert!(
            has_accordion,
            "expected PanelAccordion for Placement & relations"
        );
        assert!(!rendered.contains("More relations"));
        for expected in ["Column offset", "Stagger", "Spread", "Splay"] {
            assert!(
                rendered.contains(expected),
                "expected {expected} directly inside unified Placement & relations list"
            );
        }
    }

    #[test]
    fn outline_editor_flow_uses_solid_selection_and_compact_scope_markers() {
        use dioxus::core::{AttributeValue, Mutation};
        let mut doc = switch_document("outline-ui", "Outline UI", &["part"]);
        doc.boards[0].outline_ids.push("env".into());
        doc.outline
            .push(boardstudio_model::model::OutlineFeature::PartEnvelope {
                id: "env".into(),
                margin: 2.0,
                settings: Default::default(),
                connections: vec![],
                part_ids: vec!["part".into()],
                operation: boardstudio_model::model::Operation::Add,
            });
        let runtime = open_runtime(doc);
        let handles = FixtureHandles::default();
        let mut dom = VirtualDom::new(layout_host);
        dom.provide_root_context(runtime);
        dom.provide_root_context((false, false));
        dom.provide_root_context(InspectorSelection(Some(TreeContext::Outline {
            board_id: "board".into(),
        })));
        dom.provide_root_context(handles.clone());
        let mutations = dom.rebuild_to_vec();
        let rendered = format!("{mutations:?}");
        assert!(
            rendered.contains("Active outline") && rendered.contains("Outline corners"),
            "outline editor renders Active outline and Outline corners"
        );
        assert!(
            mutations.edits.iter().any(|edit| matches!(
                edit,
                Mutation::SetAttribute {
                    name: "data-choice-style",
                    value: AttributeValue::Text(v),
                    ..
                } if v == "mode"
            )),
            "outline corners ChoiceRow must opt into ChoiceStyle::Mode"
        );
        let state = handles.0.borrow().expect("fixture handles captured");
        let mut panels = state.store.panels.active;
        dom.in_runtime(|| panels.set(Some(boardstudio_web_ui_model::state::PanelSide::Objects)));
        let obj_mutations = dom.render_immediate_to_vec();
        assert!(
            obj_mutations.edits.iter().any(|edit| matches!(
                edit,
                Mutation::SetAttribute {
                    name: "class",
                    value: AttributeValue::Text(c),
                    ..
                } if c == "objects-tree-item is-selected"
            )) && obj_mutations.edits.iter().any(|edit| matches!(
                edit,
                Mutation::SetAttribute {
                    name: "aria-current",
                    value: AttributeValue::Text(v),
                    ..
                } if v == "true"
            )),
            "Board edge tree item must carry is-selected and aria-current=\"true\""
        );
    }

    #[test]
    fn matrix_inspector_and_key_size_opt_into_solid_choice_style() {
        use crate::ported_suite::key_selection_actions_tests::open_cross_matrix_selection;
        use dioxus::core::{AttributeValue, Mutation};
        let runtime = open_cross_matrix_selection();
        let mut dom = VirtualDom::new(layout_host);
        dom.provide_root_context(runtime);
        dom.provide_root_context((false, false));
        dom.provide_root_context(InspectorSelection(Some(TreeContext::Matrix {
            matrix_id: "matrix".into(),
        })));
        let mutations = dom.rebuild_to_vec();
        let mode_count = mutations
            .edits
            .iter()
            .filter(|edit| {
                matches!(
                    edit,
                    Mutation::SetAttribute {
                        name: "data-choice-style",
                        value: AttributeValue::Text(v),
                        ..
                    } if v == "mode"
                )
            })
            .count();
        assert!(
            mode_count >= 3,
            "expected Orientation, Diode direction, and Key size ChoiceRows to set data-choice-style=\"mode\", got {mode_count}"
        );
    }

    #[test]
    fn snap_guide_renders_single_and_dual_axis_svg_lines_and_clears_when_none() {
        use boardstudio_application::interactions::{SnapGuide, SnapGuideKind, SnapGuideLine};
        use dioxus::core::{AttributeValue, Mutation};

        let runtime = open_runtime(switch_document("snap-svg", "Snap SVG", &["part"]));
        let handles = FixtureHandles::default();
        let mut dom = VirtualDom::new(layout_host);
        dom.provide_root_context(runtime);
        dom.provide_root_context((false, false));
        dom.provide_root_context(handles.clone());
        let initial = format!("{:?}", dom.rebuild_to_vec());
        assert!(!initial.contains("data-snap-guide"));

        let state = handles.0.borrow().expect("fixture handles captured");
        let mut snap_guide = state.store.snap_guide;

        // Single-axis alignment guide.
        let single = SnapGuide {
            at: Vec2 { x: 10.0, y: 5.0 },
            from: Vec2 { x: 10.0, y: -12.0 },
            to: Vec2 { x: 10.0, y: 20.0 },
            label: "SW1 · align X".into(),
            lines: vec![SnapGuideLine {
                from: Vec2 { x: 10.0, y: -12.0 },
                to: Vec2 { x: 10.0, y: 20.0 },
                kind: SnapGuideKind::AlignmentX,
                label: "SW1 · align X".into(),
            }],
        };
        dom.in_runtime(|| snap_guide.set(Some(single)));
        let single_mutations = dom.render_immediate_to_vec();
        let single_rendered = format!("{single_mutations:?}");
        assert!(
            single_mutations.edits.iter().any(|edit| matches!(
                edit,
                Mutation::SetAttribute {
                    name: "data-snap-guide-kind",
                    value: AttributeValue::Text(v),
                    ..
                } if v == "alignment-x"
            )),
            "expected alignment-x SVG line: {single_rendered}"
        );
        assert!(single_rendered.contains("data-snap-guide-marker"));
        assert!(single_rendered.contains("SW1 · align X"));

        // Clear before rendering dual-axis so both axis lines are emitted in the same diff.
        dom.in_runtime(|| snap_guide.set(None));
        let single_cleared = format!("{:?}", dom.render_immediate_to_vec());
        assert!(!single_cleared.contains("data-snap-guide"));

        // Dual-axis guide renders both axis lines, markers, and collapsed footer text.
        let dual = SnapGuide {
            at: Vec2 { x: 10.0, y: 5.0 },
            from: Vec2 { x: 10.0, y: -12.0 },
            to: Vec2 { x: 10.0, y: 20.0 },
            label: "SW1 · align X · SW1 · align Y".into(),
            lines: vec![
                SnapGuideLine {
                    from: Vec2 { x: 10.0, y: -12.0 },
                    to: Vec2 { x: 10.0, y: 20.0 },
                    kind: SnapGuideKind::AlignmentX,
                    label: "SW1 · align X".into(),
                },
                SnapGuideLine {
                    from: Vec2 { x: -8.0, y: 5.0 },
                    to: Vec2 { x: 24.0, y: 5.0 },
                    kind: SnapGuideKind::AlignmentY,
                    label: "SW1 · align Y".into(),
                },
            ],
        };
        dom.in_runtime(|| snap_guide.set(Some(dual)));
        let dual_mutations = dom.render_immediate_to_vec();
        let dual_rendered = format!("{dual_mutations:?}");
        let has_kind = |kind: &str| {
            dual_mutations.edits.iter().any(|edit| {
                matches!(
                    edit,
                    Mutation::SetAttribute {
                        name: "data-snap-guide-kind",
                        value: AttributeValue::Text(v),
                        ..
                    } if v == kind
                )
            })
        };
        assert!(
            has_kind("alignment-x"),
            "missing alignment-x: {dual_rendered}"
        );
        assert!(
            has_kind("alignment-y"),
            "missing alignment-y: {dual_rendered}"
        );
        assert!(
            dual_rendered.contains("SW1 · align X"),
            "missing X pill label: {dual_rendered}"
        );
        assert!(
            dual_rendered.contains("SW1 · align Y"),
            "missing Y pill label: {dual_rendered}"
        );

        // Clearing snap_guide removes the SVG overlay immediately.
        dom.in_runtime(|| snap_guide.set(None));
        let cleared = dom.render_immediate_to_vec();
        let cleared_rendered = format!("{cleared:?}");
        assert!(
            cleared
                .edits
                .iter()
                .any(|edit| matches!(edit, Mutation::Remove { .. } | Mutation::ReplaceWith { .. })),
            "expected snap guide DOM removal on clear: {cleared_rendered}"
        );
        assert!(
            !cleared_rendered.contains("data-snap-guide"),
            "snap guide must not re-render after clearing: {cleared_rendered}"
        );

        // placement_snap_guide must not render when part placement projection is inactive.
        let mut placement_snap_guide = state.store.placement_snap_guide;
        dom.in_runtime(|| {
            placement_snap_guide.set(Some(SnapGuide {
                at: Vec2::default(),
                from: Vec2::default(),
                to: Vec2 { x: 10.0, y: 0.0 },
                label: "Stale placement".into(),
                lines: vec![],
            }));
        });
        let inactive_placement = format!("{:?}", dom.render_immediate_to_vec());
        assert!(
            !inactive_placement.contains("Stale placement"),
            "placement guide must not render without an active placement projection: {inactive_placement}"
        );
    }

    #[test]
    fn port_flush_snap_guide_renders_distinct_marker_and_label() {
        use boardstudio_application::interactions::{SnapGuide, SnapGuideKind, SnapGuideLine};
        use dioxus::core::{AttributeValue, Mutation};

        let runtime = open_runtime(switch_document(
            "port-flush-svg",
            "PortFlush SVG",
            &["part"],
        ));
        let handles = FixtureHandles::default();
        let mut dom = VirtualDom::new(layout_host);
        dom.provide_root_context(runtime);
        dom.provide_root_context((false, false));
        dom.provide_root_context(handles.clone());
        let _ = dom.rebuild_to_vec();

        let state = handles.0.borrow().expect("fixture handles captured");
        let mut snap_guide = state.store.snap_guide;
        let port_flush = SnapGuide {
            at: Vec2 { x: 50.0, y: 42.0 },
            from: Vec2 { x: 0.0, y: 60.0 },
            to: Vec2 { x: 100.0, y: 60.0 },
            label: "USB-C flush with board edge".into(),
            lines: vec![SnapGuideLine {
                from: Vec2 { x: 0.0, y: 60.0 },
                to: Vec2 { x: 100.0, y: 60.0 },
                kind: SnapGuideKind::PortFlush,
                label: "USB-C flush with board edge".into(),
            }],
        };
        dom.in_runtime(|| snap_guide.set(Some(port_flush)));
        let mutations = dom.render_immediate_to_vec();
        let rendered = format!("{mutations:?}");
        for (attr, expected) in [
            ("data-snap-guide-kind", "port-flush"),
            ("data-snap-guide-marker", "port-flush"),
            ("data-snap-guide-pill", "port-flush"),
        ] {
            assert!(
                mutations.edits.iter().any(|edit| matches!(
                    edit,
                    Mutation::SetAttribute {
                        name,
                        value: AttributeValue::Text(v),
                        ..
                    } if *name == attr && v == expected
                )),
                "missing {attr}={expected}: {rendered}"
            );
        }
        assert!(rendered.contains("USB-C flush with board edge"));
    }
}
