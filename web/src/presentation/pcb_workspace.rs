//! PCB-owned workspace surface composition.
use super::editor::selection_handlers;
mod interaction;
use super::pcb_scene::{PcbPartHit, PcbPartPointerDown, PcbScene};
use super::workspace_composition::{CanvasEventHandlers, SharedObjectsInput};
use super::workspace_composition::{WorkspaceInteraction, WorkspaceSurfaces, use_publish_surfaces};
use super::*;
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_web_ui_model::{AppStore, use_app_store};
use boardstudio_web_ui_shared::inspector_fields::InspectorSection;
use boardstudio_web_ui_shared::ui::toggle_group::{ToggleGroup, ToggleItem};
use dioxus::prelude::*;

pub(super) struct ToolbarInput {
    pub(super) command_label: String,
    pub(super) menu_owner_key: String,
    pub(super) open_menu: Signal<Option<objects::LayoutCommandMenu>>,
    pub(super) selection_kind: objects::LayoutSelectionKind,
    pub(super) snap_settings: objects::LayoutSnapSettings,
    pub(super) transform: objects::LayoutTransformMenuMount,
    pub(super) align: objects::LayoutAlignMount,
    pub(super) on_selection_kind: EventHandler<objects::LayoutSelectionKind>,
    pub(super) on_snap_intent: EventHandler<objects::LayoutSnapIntent>,
    pub(super) has_selection_context: bool,
    pub(super) show_relationships: bool,
    pub(super) on_show_relationships: EventHandler<()>,
}

pub(super) struct CanvasInput {
    pub(super) snapshot: AcceptedSnapshot,
    pub(super) scope: Scope,
    pub(super) view_box: String,
    pub(super) selected_ids: Vec<String>,
    pub(super) generation: u64,
    pub(super) handlers: CanvasEventHandlers,
    pub(super) on_empty_hit: EventHandler<PointerEvent>,
    pub(super) on_part_hit: EventHandler<PcbPartHit>,
    pub(super) on_part_pointer_down: EventHandler<PcbPartPointerDown>,
    pub(super) on_module_select: EventHandler<String>,
}

pub(super) struct ObjectsInput {
    pub(super) shared: SharedObjectsInput,
    pub(super) matrix_setup: objects::MatrixSetupMount,
    pub(super) on_place_component: EventHandler<super::part_placement::ComponentPlacementAction>,
    pub(super) layout_target: Signal<Option<String>>,
    pub(super) parts_query: super::parts::PartsQuery,
    pub(super) on_browse_parts: EventHandler<()>,
    pub(super) placement_error: Option<String>,
}

pub(super) fn objects(i: ObjectsInput) -> Element {
    rsx! {
        div {
            objects::Objects {
                selected_context: i.shared.selected_context, on_select: i.shared.on_select, on_navigate: i.shared.on_navigate,
                on_nudge: i.shared.on_nudge, board_setup: Some(i.shared.board_setup), matrix_setup: Some(i.matrix_setup),
                pair_created: None, on_place_component: Some(i.on_place_component), layout_target: Some(i.layout_target),
                parts_query: Some(i.parts_query), on_browse_parts: Some(i.on_browse_parts), placement_error: i.placement_error,
                matrix_inspector: None, add_object_menu_open: None,
            }
        }
    }
}

pub(super) fn toolbar(i: ToolbarInput) -> Element {
    rsx! {
        div { class: "pointer-events-none absolute inset-0 z-[12] [container:layout-toolbar/inline-size]", "data-workspace-toolbar": "pcb",
            div { class: "pointer-events-none absolute inset-x-3 top-3 max-[760px]:inset-x-2 max-[760px]:top-2",
                objects::LayoutCommandPill {
                    command_label: i.command_label, menu_owner_key: i.menu_owner_key, open_menu: i.open_menu,
                    transform: i.transform, align: i.align, selection_kind: i.selection_kind, snap_settings: i.snap_settings,
                    on_selection_kind: i.on_selection_kind, on_snap_intent: i.on_snap_intent,
                    has_selection_context: i.has_selection_context, show_relationships: i.show_relationships,
                    on_show_relationships: i.on_show_relationships,
                }
            }
        }
    }
}

pub(super) fn canvas(i: CanvasInput) -> Element {
    let h = i.handlers;
    rsx! {
        section { class: "flex min-h-0 min-w-0 flex-1", "aria-label": "PCB workspace",
            svg {
                class: "block h-full min-h-[250px] min-w-0 w-full flex-1 touch-none bg-canvas max-[760px]:min-h-0",
                view_box: "{i.view_box}", preserve_aspect_ratio: "xMidYMid meet", tabindex: "0", role: "group",
                "aria-label": "PCB layout; select a part with click, Enter, or Space, hold Space and drag to pan, or use the mouse wheel to zoom",
                onmounted: h.mount,
                onpointerdown: move |e: PointerEvent| { h.start_pan.call(e.clone()); i.on_empty_hit.call(e); },
                onpointermove: h.move_pointer, onpointerup: h.end_pointer, onpointercancel: h.cancel_pointer,
                onlostpointercapture: h.lost_capture, onkeydown: h.keyboard, onkeyup: h.key_up, onwheel: h.wheel,
                g { transform: "scale(1,-1)",
                    PcbScene {
                        snapshot: i.snapshot, scope: i.scope, selected_ids: i.selected_ids, generation: i.generation,
                        on_part_hit: i.on_part_hit, on_part_pointer_down: i.on_part_pointer_down, on_module_select: i.on_module_select,
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn PcbInspector(selected: bool, children: Element) -> Element {
    let mut wiring = use_signal(|| true);
    rsx! {
        section { aria_label: "PCB inspector",
            ToggleGroup { class: "mb-4 flex gap-0 border-b border-border", aria_label: "PCB inspector mode", horizontal: true,
                pressed: Some([if wiring() { 1usize } else { 0usize }].into_iter().collect()),
                on_pressed_change: move |p: std::collections::HashSet<usize>| {
                    if p.contains(&1) { wiring.set(true); } else if p.contains(&0) && selected { wiring.set(false); }
                },
                ToggleItem { index: 0usize, disabled: !selected, "Selection" }
                ToggleItem { index: 1usize, "Routing & nets" }
            }
            div { hidden: wiring(), inert: wiring().then_some(""),
                InspectorSection { title: "Position", default_open: true, super::inspector::Inspector {} }
            }
            div { hidden: !wiring(), inert: (!wiring()).then_some(""), {children} }
        }
    }
}

pub(super) fn pcb_source(
    store: AppStore,
    model: &ReadModel,
    current_scope: Option<Scope>,
    snapshot: &AcceptedSnapshot,
) -> Option<pcb_wiring::PcbWiringSource> {
    let instance_selection = store.instance_selection;
    current_scope
        .as_ref()
        .filter(|scope| {
            active_board_scope_matches(model, scope) && instance_selection.is_current(model)
        })
        .and_then(|scope| {
            let board_scope = scope.with_board_only();
            pcb_wiring::PcbWiringSource::new(
                snapshot,
                &board_scope,
                scope,
                model.selected_part_ids.first().map(String::as_str),
            )
        })
}

#[component]
pub(super) fn PcbWorkspace() -> Element {
    let store = use_app_store();
    match workspace_composition::session_view(store) {
        Some(view) => rsx! {
            PcbWorkspaceBody { view: workspace_composition::SessionViewHandle::new(view) }
        },
        None => rsx! {},
    }
}

#[component]
fn PcbWorkspaceBody(view: workspace_composition::SessionViewHandle) -> Element {
    let view = view.0;
    let store = use_app_store();
    let mounts = workspace_composition::use_session_mounts();
    let adapter = use_context::<SelectionAdapter>();
    let actions = use_context::<WorkbenchActions>();
    let layout_state = use_context::<layout_workspace::LayoutWorkspaceState>();
    let parts_state = use_context::<parts_workspace::PartsWorkspaceState>();
    let interaction = use_context::<WorkspaceInteraction>();
    let runtime = store.runtime();
    let workspace = store.workspace;
    let instance_selection = store.instance_selection;
    let CompactPanelState {
        mut objects_open,
        inspector_open: mut inspect_open,
    } = store.panels;
    let model = view.model.as_ref();
    let snapshot = &view.snapshot;
    let render_scope = &view.scope;
    let inspector_panel_settings = interaction.inspector_settings;
    let layout_owner = &view.owner;
    let layout_selection_kind = layout_state.selection_kind();
    let layout_snap_settings = layout_state.snap_settings();
    let layout_assembly_3d = layout_state.assembly_3d();
    let part_placement = &mounts.part_placement;
    let pcb_wiring_source = pcb_source(store, model, layout_owner.scope.clone(), snapshot);
    let wiring = use_context::<pcb_wiring::SharedPcbWiring>();
    let resolution = wiring.current_resolution(&runtime, true);
    let pcb_wiring_edit_board = on_pcb_wiring_edit_board_handler(
        runtime.clone(),
        adapter.clone(),
        render_scope.clone(),
        snapshot.token,
        workspace,
        instance_selection,
    );
    let selected_tree_context =
        workspace_composition::current_tree_context(&adapter, model, render_scope);
    let selected_module = selected_tree_context.as_ref().and_then(|selected| {
        if &selected.scope != render_scope {
            return None;
        }
        match &selected.context {
            objects::TreeContext::MountedModule {
                board_id,
                module_id,
            } if board_id == &render_scope.board_id => Some(module_id.clone()),
            _ => None,
        }
    });
    let inspector = if let Some(module_id) = selected_module {
        pcb_module_inspector::inspector(pcb_module_inspector::InspectorInput {
            runtime: runtime.clone(),
            snapshot: snapshot.clone(),
            scope: render_scope.clone(),
            module_id,
            selected_context: adapter.selected_context,
            on_place_component: part_placement.on_place_component,
        })
    } else if let Some(source) = pcb_wiring_source {
        rsx! {
            PcbInspector { selected: source.active_part_id.is_some(),
                pcb_wiring::PcbWiringInspector {
                    board_overview: true, source, resolution,
                    on_choose_controller: part_placement.on_choose_controller,
                    on_edit_board_wiring: pcb_wiring_edit_board,
                }
            }
        }
    } else {
        rsx! {}
    };

    let mut shared = SharedObjectsInput {
        selected_context: adapter.selected_context,
        on_select: actions.select_tree,
        on_navigate: actions.navigate,
        on_nudge: actions.nudge_tree,
        board_setup: mounts.board_setup.clone(),
    };
    let add_owner = LayoutOwnerIdentity {
        scope: Some(render_scope.clone()),
        token: Some(snapshot.token),
        revision: Some(snapshot.document.revision),
        workspace: Workspace::Pcb,
    };
    let add_is_current = pcb_add_layout_owner_is_current(&runtime, workspace, &add_owner);
    shared.on_select = pcb_add_outline_select_handler(
        runtime.clone(),
        workspace,
        add_owner.clone(),
        layout_assembly_3d,
        shared.on_select,
    );
    let mut matrix_setup = mounts.matrix_setup.clone();
    matrix_setup.can_open = add_is_current
        && matrix_setup.projection.is_none()
        && consume_context::<LayoutInteraction>().current().is_none();
    matrix_setup.on_open = pcb_add_layout_open_handler(
        runtime.clone(),
        workspace,
        add_owner,
        layout_assembly_3d,
        matrix_setup.on_open,
    );

    let pcb_selection_kind = selection_handlers::on_selection_kind_handler(
        selection_handlers::SelectionKindInput {
            runtime: runtime.clone(),
            adapter: adapter.clone(),
            owner: layout_owner.clone(),
            tree_cell_anchor: interaction.tree_cell_anchor.clone(),
            objects_open,
            inspect_open,
            selection_kind: layout_selection_kind,
            workspace,
            inspector_panel_settings,
        },
        Workspace::Pcb,
    );
    let pcb_snap_intent = selection_handlers::on_snap_intent_handler(
        runtime.clone(),
        layout_owner.clone(),
        layout_snap_settings,
        workspace,
        Workspace::Pcb,
    );
    let align = objects::use_canvas_align(
        runtime.clone(),
        adapter.selected_context,
        workspace,
        Workspace::Pcb,
    );
    let toolbar_selection_availability =
        super::workspace_composition::use_toolbar_selection_availability(
            interaction.tree_cell_anchor.clone(),
            layout_owner.clone(),
            layout_canvas::SceneSource {
                document: snapshot.document.clone(),
                ..mounts.camera.accepted_canvas_source.clone()
            },
            snapshot,
            model,
            selected_tree_context.clone(),
            Some(Workspace::Pcb),
        );
    let show_position_inspector = selected_tree_context.as_ref().is_none_or(|selected| {
        workspace_composition::selection_is_single_component(model, &selected.context)
    });
    let properties_available = selected_tree_context.as_ref().is_some_and(|selected| {
        matches!(
            &selected.context,
            objects::TreeContext::Matrix { .. }
                | objects::TreeContext::Row { .. }
                | objects::TreeContext::Column { .. }
                | objects::TreeContext::Key { .. }
                | objects::TreeContext::Component {
                    part_id: Some(_),
                    ..
                }
        )
    }) && show_position_inspector;
    let on_show_properties = {
        let runtime = runtime.clone();
        let owner = layout_owner.clone();
        move |_| {
            if !selection::workspace_owner_is_current(&runtime, workspace, &owner, Workspace::Pcb)
                || !properties_available
            {
                return;
            }
            pin_inspector_on_desktop(inspector_panel_settings);
            objects_open.set(false);
            inspect_open.set(true);
        }
    };
    let transform = objects::LayoutTransformMenuMount {
        properties_available,
        column_available: toolbar_selection_availability.0,
        row_available: toolbar_selection_availability.1,
        pointer_tools_visible: false,
        pointer_tools_available: false,
        active_tool: None,
        matrix_rotate_followed: None,
        on_selection_kind: pcb_selection_kind,
        on_show_properties: use_callback(on_show_properties),
        on_transform_tool: use_callback(|_| {}),
    };
    let bounds = &mounts.camera;
    let on_part_hit = interaction::part_hit(store, adapter.clone(), &view, &interaction);
    let on_part_pointer_down =
        interaction::part_pointer_down(store, adapter.clone(), &view, &mounts, &interaction);
    let on_empty_hit = interaction::empty_hit(store, adapter, &view);
    let surfaces = WorkspaceSurfaces {
        objects: objects(ObjectsInput {
            shared,
            matrix_setup,
            on_place_component: part_placement.on_place_component,
            layout_target: mounts.layout_target,
            parts_query: parts_state.query(),
            on_browse_parts: actions.browse_parts,
            placement_error: mounts.placement_error(),
        }),
        inspector,
        toolbar: toolbar(ToolbarInput {
            command_label: "PCB commands".to_owned(),
            menu_owner_key: format!("{layout_owner:?}"),
            open_menu: layout_state.command_menu(),
            selection_kind: layout_selection_kind(),
            snap_settings: layout_snap_settings.read().clone(),
            transform,
            align,
            on_selection_kind: pcb_selection_kind,
            on_snap_intent: pcb_snap_intent,
            show_relationships: false,
            has_selection_context: false,
            on_show_relationships: use_callback(|()| {}),
        }),
        canvas: canvas(CanvasInput {
            snapshot: snapshot.clone(),
            scope: render_scope.clone(),
            view_box: bounds.view_box.clone(),
            selected_ids: model.selected_part_ids.clone(),
            generation: render_scope.scope_epoch,
            handlers: mounts.handlers.clone(),
            on_empty_hit,
            on_part_hit,
            on_part_pointer_down,
            on_module_select: actions.select_module,
        }),
        status: rsx! {},
        layers: rsx! { pcb_layers::PcbLayerControls { initially_open: false, snapshot: snapshot.clone(), scope: render_scope.clone() } },
    };
    use_publish_surfaces(Workspace::Pcb, surfaces);
    rsx! {}
}

fn pcb_add_layout_owner_is_current(
    runtime: &Runtime,
    workspace: Signal<Workspace>,
    owner: &LayoutOwnerIdentity,
) -> bool {
    let Some(scoped) = owner.scoped_owner() else {
        return false;
    };
    if !scoped.matches_model(
        &runtime.model(),
        runtime.scope().as_ref(),
        Some(workspace()),
    ) {
        return false;
    }
    let m = runtime.model();
    let rev = scoped.revision;
    m.lifecycle == Lifecycle::Ready
        && matches!(
            m.durability,
            Durability::Saved { revision } | Durability::Saving { revision } if revision == rev
        )
        && m.display_preview.is_none()
        && m.gesture.is_none()
        && m.accepted.as_ref().is_some_and(|s| {
            s.document
                .boards
                .iter()
                .any(|b| b.id == scoped.scope.board_id)
        })
}

fn pcb_add_layout_open_handler(
    runtime: Rc<Runtime>,
    mut workspace: Signal<Workspace>,
    owner: LayoutOwnerIdentity,
    mut assembly_3d: Signal<bool>,
    on_open: EventHandler<()>,
) -> EventHandler<()> {
    use_callback(move |_| {
        if pcb_add_layout_owner_is_current(&runtime, workspace, &owner) {
            workspace.set(Workspace::Layout);
            assembly_3d.set(false);
            on_open.call(());
        }
    })
}

fn pcb_add_outline_select_handler(
    runtime: Rc<Runtime>,
    mut workspace: Signal<Workspace>,
    owner: LayoutOwnerIdentity,
    mut assembly_3d: Signal<bool>,
    on_select: EventHandler<objects::TreeSelectRequest>,
) -> EventHandler<objects::TreeSelectRequest> {
    use_callback(move |req: objects::TreeSelectRequest| {
        let objects::TreeContext::Outline { board_id } = &req.context else {
            on_select.call(req);
            return;
        };
        if owner
            .scope
            .as_ref()
            .is_some_and(|s| board_id == &s.board_id && req.scope == *s)
            && pcb_add_layout_owner_is_current(&runtime, workspace, &owner)
        {
            workspace.set(Workspace::Layout);
            assembly_3d.set(false);
            on_select.call(req);
        }
    })
}

pub(super) fn on_pcb_wiring_edit_board_handler(
    runtime: Rc<Runtime>,
    adapter: SelectionAdapter,
    scope: Scope,
    token: boardstudio_application::SnapshotToken,
    workspace: Signal<Workspace>,
    instance_selection: InstanceSelection,
) -> EventHandler<()> {
    use_callback(move |()| {
        if workspace() != Workspace::Pcb || runtime.scope().as_ref() != Some(&scope) {
            return;
        }
        let model = runtime.model();
        if !active_board_scope_matches(&model, &scope) || !instance_selection.is_current(&model) {
            return;
        }
        let Some(snapshot) = model
            .accepted
            .as_ref()
            .filter(|snapshot| snapshot.token == token)
        else {
            return;
        };
        if !snapshot
            .document
            .boards
            .iter()
            .any(|board| board.id == scope.board_id)
        {
            return;
        }
        workspace_composition::clear_selection(&runtime, &adapter);
    })
}
