//! PCB-owned vertical-slice workspace root and direct `WorkspaceChrome` composition.
mod bounds;
mod interaction;

pub use bounds::pcb_bounds;

use crate::pcb_layers::PcbLayerControls;
use crate::pcb_module_inspector;
use crate::pcb_scene::PcbScene;
use crate::pcb_wiring::{
    PcbNetsPanel, PcbWiringInspector, PcbWiringSource, current_plan_for, resolve_selected_net,
};
use crate::runtime::Runtime;
use boardstudio_application::{
    AcceptedSnapshot, EditResolver, ReadModel, Resolution, Scope, SnapshotToken,
};
use boardstudio_core_electronics::electrical::ElectricalMode;
use boardstudio_model::model::{EditOperation, PartKind};
use boardstudio_web_ui_model::{
    AppStore, PtrArc, Workspace,
    handoffs::LayoutPlacementBridge,
    selection::{self, SelectionAdapter, active_board_scope_matches},
    state::{ActiveSelectionKind, Assembly3dMode, InstanceSelection, TreeCellAnchorSlot},
    tree::{LayoutSelectionKind, TreeContext},
    use_app_store,
    wiring::PcbWiringResolution,
};
use boardstudio_web_ui_shared::{
    canvas_surface::{
        CanvasGestureHost, WorkspaceCanvasInput, svg_canvas_viewport, use_workspace_canvas,
    },
    panels::WorkspacePanelTabs,
    pcb_wiring::SharedPcbWiring,
    viewport_3d::{
        assembly_viewer::AssemblyViewer3d,
        morph::{board_midplane_z, render_morphed_stage, use_stage_morph},
    },
    workbench_actions::{WorkbenchActions, design_consumer_view_mode_handler},
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
use dioxus::prelude::*;
use std::rc::Rc;

#[component]
pub fn PcbWorkspace(#[props(default)] guide: ChromeGuideSlots) -> Element {
    let store = use_app_store();
    // Keep the canonical Layout preview warm across this workspace's 2D <-> 3D toggles.
    boardstudio_web_ui_shared::viewport_3d::sources::use_layout_preview_retention(store.runtime());
    let render_scope = store.scope.read().clone();
    let snapshot = store.accepted_snapshot();
    match (render_scope, snapshot) {
        (Some(render_scope), Some(snapshot)) => rsx! {
            PcbWorkspaceBody { render_scope, snapshot, guide }
        },
        _ => rsx! {},
    }
}

#[component]
fn PcbWorkspaceBody(
    render_scope: Scope,
    snapshot: AcceptedSnapshot,
    guide: ChromeGuideSlots,
) -> Element {
    let store = use_app_store();
    let runtime = store.runtime();
    let _ = store.selection.read();
    let _ = store.snap_guide.read();
    let _ = store.instance_selection.0.read();

    let adapter = use_context::<SelectionAdapter>();
    let actions = use_context::<WorkbenchActions>();
    let gesture_host = use_context::<CanvasGestureHost>();
    let wiring = use_context::<SharedPcbWiring>();
    let placement_bridge = use_context::<LayoutPlacementBridge>();
    let assembly_3d = use_context::<Assembly3dMode>().0;
    let tree_cell_anchor = use_context::<TreeCellAnchorSlot>().0;
    let fallback_selection_kind = use_signal(LayoutSelectionKind::default);
    let selection_kind =
        try_use_context::<ActiveSelectionKind>().map_or(fallback_selection_kind, |slot| slot.0);

    let model = runtime.model();
    let document = store.resolved_document_or(&snapshot);
    let scene = store.displayed_scene(&snapshot);
    let layout_owner =
        selection::workspace_owner(Some(render_scope.clone()), Some(&snapshot), Workspace::Pcb);
    let on_view_mode = design_consumer_view_mode_handler(
        runtime.clone(),
        store.workspace,
        layout_owner.clone(),
        assembly_3d,
    );

    let resolved_doc = PtrArc(document.clone());
    let canvas_out = use_workspace_canvas(WorkspaceCanvasInput {
        store,
        model: &model,
        snapshot: &snapshot,
        document,
        scene,
        render_scope: &render_scope,
        layout_owner: &layout_owner,
        active_workspace: Workspace::Pcb,
        assembly_3d,
        gesture_host: Some(&gesture_host),
        workspace_bounds: pcb_bounds(&snapshot, &render_scope),
        selection_bounds: None,
    });
    let pcb_wiring_source = pcb_source(store, &model, layout_owner.scope.clone(), &snapshot);
    let resolution = wiring.current_resolution(&runtime, true);

    // ToolDock flyout state: selection scope, wiring mode/resolve, layer
    // visibility, and 2D/3D view. Mirrors the reference `TOOLBARS.pcb`
    // lanes (Select > | Wiring > | Layers > | View >).
    let mut selection_kind_dock = selection_kind;
    let anchor_for_kind = tree_cell_anchor.clone();
    let on_select_kind = use_callback(move |kind: LayoutSelectionKind| {
        if (store.workspace)() != Workspace::Pcb {
            return;
        }
        selection_kind_dock.set(kind);
        anchor_for_kind.borrow_mut().take();
    });

    let wiring_pending = matches!(resolution, PcbWiringResolution::Pending { .. });
    let wiring_plan_ready = matches!(resolution, PcbWiringResolution::Current { .. });
    let current_mode = resolved_doc
        .hardware
        .as_ref()
        .and_then(|hardware| {
            hardware
                .boards
                .iter()
                .find(|board| board.board_id == render_scope.board_id)
        })
        .map_or(ElectricalMode::Matrix, |board| board.mode);
    let has_controller = resolved_doc
        .boards
        .iter()
        .find(|board| board.id == render_scope.board_id)
        .is_some_and(|board| {
            board.part_ids.iter().any(|part_id| {
                resolved_doc
                    .parts
                    .iter()
                    .find(|part| part.id == *part_id)
                    .and_then(|part| {
                        resolved_doc
                            .definitions
                            .iter()
                            .find(|definition| definition.id == part.definition_id)
                    })
                    .is_some_and(|definition| {
                        matches!(&definition.kind, PartKind::Controller)
                            || definition
                                .generator
                                .as_ref()
                                .is_some_and(|generator| generator.source.contains("/mcu_"))
                    })
            })
        });
    let on_resolve_wiring = wiring.on_resolve;
    let on_set_wiring_mode = use_callback({
        let runtime = runtime.clone();
        let workspace = store.workspace;
        let instance_selection = store.instance_selection;
        let owner = layout_owner.clone();
        move |mode: ElectricalMode| {
            if !selection::workspace_owner_is_current(&runtime, workspace, &owner, Workspace::Pcb)
                || !instance_selection.is_current(&runtime.model())
            {
                return;
            }
            let Some(board_id) = owner.scope.as_ref().map(|scope| scope.board_id.clone()) else {
                return;
            };
            if let Err(message) = runtime.commit(
                "pcb-wiring-mode",
                EditResolver::new("pcb-wiring-mode", move |accepted: &AcceptedSnapshot| {
                    if !accepted
                        .document
                        .boards
                        .iter()
                        .any(|board| board.id == board_id)
                    {
                        return Resolution::Retire("The board was deleted.".into());
                    }
                    let current = accepted
                        .document
                        .hardware
                        .as_ref()
                        .and_then(|hardware| {
                            hardware
                                .boards
                                .iter()
                                .find(|board| board.board_id == board_id)
                        })
                        .map_or(ElectricalMode::Matrix, |board| board.mode);
                    if current == mode {
                        return Resolution::Unchanged;
                    }
                    Resolution::submit(
                        vec![board_id.clone()],
                        EditOperation::SetWiringMode {
                            board_id: board_id.clone(),
                            mode,
                        },
                    )
                }),
            ) {
                runtime.report(message);
            }
        }
    });

    let mut hidden_layers = store.layers.hidden;
    let hidden = hidden_layers();
    let mut footprints = store.layers.footprints;
    let footprints_visible = footprints() && !hidden.contains("Footprints");
    let on_toggle_footprints = use_callback(move |()| footprints.set(!footprints()));
    let pcb_wiring_edit_board = on_pcb_wiring_edit_board_handler(
        runtime.clone(),
        adapter.clone(),
        render_scope.clone(),
        snapshot.token,
        store.workspace,
        store.instance_selection,
    );

    let selected_tree_context = selection::current_tree_context(&adapter, &model, &render_scope);
    let selected_module = selected_tree_context.as_ref().and_then(|selected| {
        if selected.scope != render_scope {
            return None;
        }
        match &selected.context {
            TreeContext::MountedModule {
                board_id,
                module_id,
            } if board_id == &render_scope.board_id => Some(module_id.clone()),
            _ => None,
        }
    });

    let net_owner = boardstudio_web_ui_shared::use_owner_generation(&render_scope);
    let mut net_selection = use_signal(|| None::<(u64, String)>);
    let on_select_net = use_callback(move |id: Option<String>| {
        net_selection.set(id.map(|id| (net_owner, id)));
    });
    let selected_net = net_selection
        .read()
        .as_ref()
        .filter(|(owner, _)| *owner == net_owner)
        .and_then(|(_, id)| {
            let board = resolved_doc
                .boards
                .iter()
                .find(|board| board.id == render_scope.board_id)?;
            let matching_plan = pcb_wiring_source
                .as_ref()
                .and_then(|source| current_plan_for(&resolution, &source.identity));
            let preview_nets = matching_plan
                .as_ref()
                .map_or(&[][..], |plan| plan.nets.as_slice());
            resolve_selected_net(&resolved_doc, board, preview_nets, id).cloned()
        });
    let export_return_handoff = try_use_context::<
        Signal<
            Option<(
                boardstudio_web_ui_model::handoffs::ExportReturnRow,
                Option<Workspace>,
            )>,
        >,
    >();
    let active_export_return = export_return_handoff
        .and_then(|handoff| handoff())
        .and_then(|(row, applied)| applied.is_none().then_some(row));
    let on_export_return = use_callback(move |_row_id: String| {
        if let Some(mut handoff) = export_return_handoff {
            let current = handoff.peek().clone();
            if let Some((row, _)) = current {
                handoff.set(Some((row, Some(Workspace::Pcb))));
            }
        }
        let mut ws = store.workspace;
        ws.set(Workspace::Export);
    });
    let inspector = if let Some(module_id) = selected_module {
        pcb_module_inspector::inspector(pcb_module_inspector::InspectorInput {
            runtime: runtime.clone(),
            snapshot: snapshot.clone(),
            scope: render_scope.clone(),
            module_id,
            selected_context: adapter.selected_context,
            on_place_component: placement_bridge.on_place_component,
        })
    } else if let Some(source) = pcb_wiring_source.clone() {
        rsx! {
            PcbWiringInspector {
                source,
                resolution: resolution.clone(),
                on_choose_controller: placement_bridge.on_choose_controller,
                on_edit_board_wiring: pcb_wiring_edit_board,
                export_return: active_export_return,
                on_export_return,
            }
        }
    } else {
        rsx! {}
    };

    let objects = rsx! {
        PcbNetsPanel {
            source: pcb_wiring_source,
            resolution,
            selected_net: selected_net.clone(),
            on_select_net,
        }
    };

    let on_part_hit = interaction::part_hit(
        store,
        adapter.clone(),
        render_scope.clone(),
        snapshot.token,
        layout_owner.clone(),
        tree_cell_anchor.clone(),
        selection_kind,
    );
    let on_part_pointer_down = interaction::part_pointer_down(interaction::PartPointerDownInput {
        store,
        adapter: adapter.clone(),
        scope: render_scope.clone(),
        svg: canvas_out.svg,
        owner: layout_owner,
        accepted_token: snapshot.token,
        accepted_revision: snapshot.document.revision,
        tree_cell_anchor,
        gesture_host: gesture_host.clone(),
        bounds: &canvas_out.scene_bounds,
        selection_kind,
    });
    let on_empty_hit = interaction::empty_hit(
        store,
        adapter,
        render_scope.clone(),
        snapshot.token,
        gesture_host,
    );

    let focused_finding =
        try_use_context::<boardstudio_web_ui_shared::findings_inspector::FindingNavigator>()
            .and_then(|nav| nav.current_focused_finding());
    let is_3d = assembly_3d();
    let morph = use_stage_morph(
        is_3d,
        true,
        store.camera,
        canvas_out.scene_bounds.bounds,
        canvas_out.surface_size,
        board_midplane_z(&resolved_doc, &render_scope.board_id),
    );
    let render_pcb_2d = |handlers, empty_hit| {
        rsx! {
            section { class: "flex min-h-0 min-w-0 flex-1", "aria-label": "PCB workspace",
                {svg_canvas_viewport(
                    "block h-full min-h-[250px] min-w-0 w-full flex-1 touch-none bg-canvas max-[760px]:min-h-0",
                    "PCB layout; select a part with click, Enter, or Space, hold Space and drag to pan, or use the mouse wheel to zoom",
                    canvas_out.scene_bounds.bounds,
                    handlers,
                    empty_hit,
                    rsx! {
                        PcbScene {
                            snapshot: snapshot.clone(),
                            document: resolved_doc.clone(),
                            scope: render_scope.clone(),
                            selected_ids: model.selected_part_ids.clone(),
                            selected_net: selected_net.clone(),
                            generation: render_scope.scope_epoch,
                            on_part_hit,
                            on_part_pointer_down,
                            on_module_select: actions.select_module,
                        }
                    },
                )}
            }
        }
    };
    let canvas = render_morphed_stage(
        morph.view(),
        || render_pcb_2d(canvas_out.handlers, Some(on_empty_hit)),
        || render_pcb_2d(Some(morph.inert_handlers), None),
        || {
            rsx! {
                AssemblyViewer3d {
                    focused_finding,
                    on_mounted_module_pick: Some(actions.select_module),
                    morph_tween: morph.tween,
                    on_morph_settled: Some(morph.on_settled),
                    on_first_frame: Some(morph.on_first_frame),
                }
            }
        },
    );
    // Only over the live 2D stage, never over the fading 3D stage while exiting.
    let layers = morph.nodes.settled_2d.then(|| {
        rsx! {
            PcbLayerControls {
                initially_open: false,
                snapshot,
                document: resolved_doc,
                scope: render_scope,
            }
        }
    });

    let _ = &canvas_out.dock_state;
    use boardstudio_web_ui_shared::tool_dock::{
        DockDivider, DockIcon, DockMenu, DockMenuItem, ToolDock,
    };
    let pcb_dock = rsx! {
        ToolDock { aria_label: "PCB tools",
            DockMenu { id: "select", label: "Select".to_owned(), icon: DockIcon::Target,
                for (kind, icon) in LayoutSelectionKind::ALL.into_iter().zip([
                    DockIcon::Grid, DockIcon::Row, DockIcon::Column, DockIcon::Key, DockIcon::Part,
                ]) {
                    DockMenuItem {
                        key: "{kind.label()}",
                        label: kind.label().to_owned(),
                        icon: Some(icon),
                        checked: Some(selection_kind() == kind),
                        onclick: move |_| on_select_kind.call(kind),
                    }
                }
            }
            DockDivider {}
            DockMenu { id: "wiring", label: "Wiring".to_owned(), icon: DockIcon::Refresh,
                DockMenuItem {
                    icon: Some(DockIcon::Refresh),
                    label: if wiring_pending { "Resolving…".to_owned() } else { "Auto-resolve".to_owned() },
                    disabled: wiring_pending || !has_controller,
                    onclick: move |_| on_resolve_wiring.call(()),
                }
                DockMenuItem {
                    label: "Matrix".to_owned(), icon: Some(DockIcon::Grid),
                    checked: Some(current_mode == ElectricalMode::Matrix),
                    disabled: !wiring_plan_ready,
                    onclick: move |_| on_set_wiring_mode.call(ElectricalMode::Matrix),
                }
                DockMenuItem {
                    label: "Direct".to_owned(), icon: Some(DockIcon::Link),
                    checked: Some(current_mode == ElectricalMode::Direct),
                    disabled: !wiring_plan_ready,
                    onclick: move |_| on_set_wiring_mode.call(ElectricalMode::Direct),
                }
            }
            DockDivider {}
            DockMenu { id: "layers", label: "Layers".to_owned(), icon: DockIcon::Layers,
                for (id, label) in [
                    ("F.Cu", "F.Cu"),
                    ("B.Cu", "B.Cu"),
                    ("Edge.Cuts", "Edge.Cuts"),
                    ("Pads", "Pads"),
                    ("Holes", "Holes"),
                    ("Courtyards", "Courtyards"),
                    ("References", "References"),
                ] {
                    {
                        let shown = !hidden.contains(id);
                        rsx! {
                            DockMenuItem {
                                key: "{id}",
                                label: label.to_owned(),
                                checked: Some(shown),
                                keep_open: true,
                                onclick: move |_| {
                                    let mut next = hidden_layers.peek().clone();
                                    if !next.insert(id.to_owned()) {
                                        next.remove(id);
                                    }
                                    hidden_layers.set(next);
                                },
                            }
                        }
                    }
                }
            }
            DockDivider {}
            DockMenu { id: "view", label: "View".to_owned(), icon: DockIcon::Eye,
                DockMenuItem {
                    label: "2D".to_owned(), icon: Some(DockIcon::Grid),
                    checked: Some(!is_3d),
                    onclick: move |_| on_view_mode.call(false),
                }
                DockMenuItem {
                    label: "3D".to_owned(), icon: Some(DockIcon::Cube),
                    checked: Some(is_3d),
                    onclick: move |_| on_view_mode.call(true),
                }
                if !is_3d {
                    DockMenuItem {
                        label: "Footprints".to_owned(), icon: Some(DockIcon::Layers),
                        checked: Some(footprints_visible),
                        keep_open: true,
                        onclick: move |_| on_toggle_footprints.call(()),
                    }
                }
            }
        }
    };

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Pcb,
            panel_tabs: WorkspacePanelTabs::for_workspace(Workspace::Pcb),
            objects: Some(objects),
            layers,
            inspector: Some(inspector),
            tool_dock: Some(pcb_dock),
            canvas,
            guide,
        }
    }
}

pub fn pcb_source(
    store: AppStore,
    model: &ReadModel,
    current_scope: Option<Scope>,
    snapshot: &AcceptedSnapshot,
) -> Option<PcbWiringSource> {
    let instance_selection = store.instance_selection;
    current_scope
        .as_ref()
        .filter(|scope| {
            active_board_scope_matches(model, scope) && instance_selection.is_current(model)
        })
        .and_then(|scope| {
            let board_scope = scope.with_board_only();
            PcbWiringSource::new(
                snapshot,
                &board_scope,
                scope,
                model.selected_part_ids.first().map(String::as_str),
            )
        })
}

fn on_pcb_wiring_edit_board_handler(
    runtime: Rc<Runtime>,
    adapter: SelectionAdapter,
    scope: Scope,
    token: SnapshotToken,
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
        selection::clear_selection(&runtime, &adapter);
    })
}

#[test]
fn pcb_layers_mount_when_the_same_chrome_returns_from_3d() {
    use boardstudio_web_ui_model::store::use_app_store_test_provider;
    use boardstudio_web_ui_shared::layer_dock::use_layer_dock_provider;
    use dioxus::core::Mutation;
    use std::cell::Cell;

    fn host(handle: Rc<Cell<Option<Signal<bool>>>>) -> Element {
        let store = use_app_store_test_provider(use_hook(|| Runtime::new().unwrap()));
        use_hook(|| {
            boardstudio_web_ui_shared::panels::select_panel(
                store.panels,
                Some(crate::PanelSide::Objects),
            )
        });
        use_context_provider(|| store.panels);
        use_layer_dock_provider();
        let settled_2d = use_signal(|| false);
        handle.set(Some(settled_2d));
        let layers = settled_2d().then(|| rsx! { {"PCB layers"} });
        rsx! { WorkspaceChrome { workspace: Workspace::Pcb, layers, canvas: rsx! {} } }
    }

    let handle = Rc::new(Cell::new(None));
    let mut dom = VirtualDom::new_with_props(host, handle.clone());
    let mounted = |edits: Vec<Mutation>| {
        edits.iter().any(
            |edit| matches!(edit, Mutation::CreateTextNode { value, .. } if value == "PCB layers"),
        )
    };
    assert!(!mounted(dom.rebuild_to_vec().edits));
    handle.get().unwrap().set(true);
    assert!(mounted(dom.render_immediate_to_vec().edits));
}
