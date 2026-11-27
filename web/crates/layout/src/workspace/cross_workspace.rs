//! Cross-workspace components exported by Layout for PCB, Export, and Setup Guide.

use crate::objects::{
    self, LayoutToolbarParts, LayoutWorkspaceState, Objects, TreeContext, TreeSelectRequest,
    layout_scope_choices,
};
use crate::workspace::runtime_providers::LayoutRuntimeHandle;
use crate::workspace::selection_handlers::{tree_select_to_ui, use_selection_kind_handler};
use boardstudio_application::{Durability, EditResolver, Lifecycle, Resolution};
use boardstudio_core_mechanical::electrical::ElectricalMode;
use boardstudio_model::model::{EditOperation, PartKind};
use boardstudio_web_parts::parts::{ControllerSetupPicker, PartsQuery};
use boardstudio_web_parts::workspace::PartsWorkspaceState;
use boardstudio_web_ui_model::{
    Workspace,
    selection::{SelectionAdapter, workspace_owner_is_current},
    state::{Assembly3dMode, LayoutOwnerIdentity},
    use_app_store,
    wiring::PcbWiringResolution,
};
use boardstudio_web_ui_shared::{
    panels::WorkspacePanelSettings,
    pcb_wiring::SharedPcbWiring,
    stage_toolbar::{
        StageToolbarConfig, StageToolbarGroup, render_stage_toolbar, stage_separator,
        stage_view_shelf, use_stage_toolbar_state,
    },
    workbench_actions::{WorkbenchActions, design_consumer_view_mode_handler},
};
use dioxus::prelude::*;
use std::rc::Rc;

struct DockObjectsInputs {
    query: PartsQuery,
    browse: Option<EventHandler<()>>,
    on_select: EventHandler<TreeSelectRequest>,
    on_navigate: EventHandler<(boardstudio_application::Scope, String, Option<String>)>,
    on_nudge: EventHandler<boardstudio_web_ui_model::tree::TreeNudgeRequest>,
}

fn use_dock_objects_inputs(
    parts_query: Option<PartsQuery>,
    on_browse_parts: Option<EventHandler<()>>,
) -> DockObjectsInputs {
    let actions = try_use_context::<WorkbenchActions>();
    let parts_state = try_use_context::<PartsWorkspaceState>();
    let fallback_query = use_signal(String::new);
    let query = parts_query
        .or_else(|| parts_state.map(PartsWorkspaceState::query))
        .unwrap_or(fallback_query);
    let browse = on_browse_parts.or_else(|| actions.map(|a| a.browse_parts));
    let on_select = use_callback(move |req: TreeSelectRequest| {
        if let Some(a) = actions {
            a.select_tree.call(tree_select_to_ui(req));
        }
    });
    DockObjectsInputs {
        query,
        browse,
        on_select,
        on_navigate: actions.map(|a| a.navigate).unwrap_or_default(),
        on_nudge: actions.map(|a| a.nudge_tree).unwrap_or_default(),
    }
}

/// Objects tree mounted in the Layout and Export workspace docks.
#[component]
pub fn ExportObjects(
    #[props(default)] parts_query: Option<PartsQuery>,
    #[props(default)] on_browse_parts: Option<EventHandler<()>>,
) -> Element {
    let adapter = use_context::<SelectionAdapter>();
    let layout_state = use_context::<LayoutWorkspaceState>();
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let dock = use_dock_objects_inputs(parts_query, on_browse_parts);
    rsx! {
        div { class: "block h-auto overflow-visible",
            Objects {
                selected_context: adapter.selected_context,
                on_select: dock.on_select,
                on_navigate: dock.on_navigate,
                on_nudge: dock.on_nudge,
                matrix_setup: Some(bundle.matrix_setup.clone()),
                matrix_inspector: Some(bundle.matrix_inspector.clone()),
                pair_created: Some(bundle.pair_created_selection),
                on_place_component: Some(bundle.part_placement.on_place_component),
                layout_target: Some(bundle.layout_target),
                parts_query: Some(dock.query),
                on_browse_parts: dock.browse,
                placement_error: bundle.placement_error(),
                add_object_menu_open: Some(layout_state.add_object_menu_open()),
            }
        }
    }
}

/// Unified trigger-row + second-row shelf toolbar for the PCB workspace
/// (`Select > | Wiring > | Layers > | View >`). Align/Transform/Snap remain
/// intentionally owned by the Layout workspace per the OpenDesign PCB toolbar.
pub fn use_pcb_toolbar_parts(visible: bool) -> LayoutToolbarParts {
    let store = use_app_store();
    let adapter = use_context::<SelectionAdapter>();
    let panels = use_context::<WorkspacePanelSettings>();
    let wiring = try_use_context::<SharedPcbWiring>();
    let assembly_3d = use_context::<Assembly3dMode>().0;
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let layout_state = bundle.layout_state;
    let toolbar_state = use_stage_toolbar_state(visible);

    let snapshot = store.accepted_snapshot();
    let scope = store.scope.read().clone();
    let model = store.runtime().model();
    let layout_owner = LayoutOwnerIdentity {
        scope: scope.clone(),
        token: model.accepted.as_ref().map(|s| s.token),
        revision: model.accepted.as_ref().map(|s| s.document.revision),
        workspace: Workspace::Pcb,
    };
    let on_view_mode = design_consumer_view_mode_handler(
        store.runtime(),
        store.workspace,
        layout_owner.clone(),
        assembly_3d,
    );
    let selection_kind_signal = layout_state.selection_kind();
    let on_selection_kind = use_selection_kind_handler(
        store,
        &adapter,
        &panels,
        layout_state,
        bundle.tree_cell_anchor.clone(),
        &layout_owner,
        Workspace::Pcb,
    );
    let on_set_wiring_mode = use_callback({
        let runtime = store.runtime();
        let workspace = store.workspace;
        let instance_selection = store.instance_selection;
        let owner = layout_owner.clone();
        move |mode: ElectricalMode| {
            if !workspace_owner_is_current(&runtime, workspace, &owner, Workspace::Pcb)
                || !instance_selection.is_current(&runtime.model())
            {
                return;
            }
            let Some(board_id) = owner.scope.as_ref().map(|s| s.board_id.clone()) else {
                return;
            };
            if let Err(message) = runtime.commit(
                "pcb-wiring-mode",
                EditResolver::new("pcb-wiring-mode", move |accepted| {
                    if !accepted.document.boards.iter().any(|b| b.id == board_id) {
                        return Resolution::Retire("The board was deleted.".into());
                    }
                    let current = accepted
                        .document
                        .hardware
                        .as_ref()
                        .and_then(|hw| hw.boards.iter().find(|b| b.board_id == board_id))
                        .map_or(ElectricalMode::Matrix, |b| b.mode);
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

    let (Some(snapshot), Some(scope)) = (snapshot, scope) else {
        return (rsx! {}, None, false);
    };
    let document = store.resolved_document_or(&snapshot);
    let current_mode = document
        .hardware
        .as_ref()
        .and_then(|hw| hw.boards.iter().find(|b| b.board_id == scope.board_id))
        .map_or(ElectricalMode::Matrix, |b| b.mode);
    let has_controller = document
        .boards
        .iter()
        .find(|b| b.id == scope.board_id)
        .is_some_and(|board| {
            board.part_ids.iter().any(|part_id| {
                document
                    .parts
                    .iter()
                    .find(|part| part.id == *part_id)
                    .and_then(|part| {
                        document
                            .definitions
                            .iter()
                            .find(|d| d.id == part.definition_id)
                    })
                    .is_some_and(|def| {
                        matches!(&def.kind, PartKind::Controller)
                            || def
                                .generator
                                .as_ref()
                                .is_some_and(|g| g.source.contains("/mcu_"))
                    })
            })
        });
    let wiring_resolution = wiring
        .as_ref()
        .map(|w| w.current_resolution(&store.runtime(), true))
        .unwrap_or(PcbWiringResolution::Idle);
    let wiring_pending = matches!(wiring_resolution, PcbWiringResolution::Pending { .. });
    let wiring_plan_ready = matches!(wiring_resolution, PcbWiringResolution::Current { .. });
    let selection_kind = selection_kind_signal();
    let is_3d = assembly_3d();
    let hidden_layers = (store.layers.hidden)();
    let active_group = toolbar_state.active();
    let shelf_content = match active_group {
        Some("select") => layout_scope_choices(selection_kind, on_selection_kind),
        Some("wiring") => rsx! {
            if let Some(wiring) = wiring {
                button {
                    r#type: "button",
                    class: "layout-toolbar-control",
                    aria_label: "Auto-resolve wiring",
                    disabled: wiring_pending || !has_controller,
                    onclick: move |_| wiring.on_resolve.call(()),
                    svg {
                        class: "size-3.5 shrink-0 fill-none stroke-current stroke-[1.6] [stroke-linecap:round] [stroke-linejoin:round]",
                        view_box: "0 0 24 24",
                        "aria-hidden": "true",
                        path { d: "M3 12a9 9 0 0 1 15-6.7L21 8" }
                        path { d: "M21 3v5h-5" }
                        path { d: "M21 12a9 9 0 0 1-15 6.7L3 16" }
                        path { d: "M3 21v-5h5" }
                    }
                    span { if wiring_pending { "Resolving…" } else { "Auto-resolve" } }
                }
                {stage_separator()}
            }
            div { class: "layout-toolbar-controls", role: "group", aria_label: "Wiring mode",
                for (label, mode) in [
                    ("Matrix", ElectricalMode::Matrix),
                    ("Direct", ElectricalMode::Direct),
                ] {
                    button {
                        key: "{label}",
                        r#type: "button",
                        class: "layout-toolbar-control",
                        aria_label: label,
                        aria_pressed: current_mode == mode,
                        disabled: !wiring_plan_ready,
                        onclick: move |_| on_set_wiring_mode.call(mode),
                        "{label}"
                    }
                }
            }
        },
        Some("layers") => {
            if is_3d {
                rsx! { span { class: "layout-toolbar-note", "Switch to 2D to toggle PCB layers." } }
            } else {
                let mut hidden_signal = store.layers.hidden;
                rsx! {
                    div { class: "layout-toolbar-controls", role: "group", aria_label: "PCB layer visibility",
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
                                let shown = !hidden_layers.contains(id);
                                rsx! {
                                    button {
                                        key: "{id}",
                                        r#type: "button",
                                        class: "layout-toolbar-control",
                                        aria_label: "Toggle {label} layer",
                                        aria_pressed: shown,
                                        onclick: move |_| {
                                            let mut next = hidden_signal.peek().clone();
                                            if !next.insert(id.to_owned()) {
                                                next.remove(id);
                                            }
                                            hidden_signal.set(next);
                                        },
                                        "{label}"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Some("view") => stage_view_shelf("PCB view mode", is_3d, on_view_mode, None),
        _ => rsx! {},
    };
    render_stage_toolbar(StageToolbarConfig {
        group_id: Some("m1-pcb-command-pill"),
        shelf_id: "m1-pcb-toolbar-shelf",
        aria_label: "PCB commands".to_owned(),
        groups: vec![
            StageToolbarGroup::new("select", "m1-pcb-select-trigger", "Select")
                .with_description(selection_kind.label()),
            StageToolbarGroup::new("wiring", "m1-pcb-wiring-trigger", "Wiring"),
            StageToolbarGroup::new("layers", "m1-pcb-layers-toolbar-trigger", "Layers"),
            StageToolbarGroup::new("view", "m1-pcb-view-trigger", "View"),
        ],
        active_group,
        on_toggle: toolbar_state.on_toggle,
        on_close: toolbar_state.on_close,
        leading: None,
        trailing: None,
        shelf_content,
        visible,
    })
}

/// Add-object & matrix-entry strip mounted in the PCB Objects dock.
#[component]
pub fn PcbAddObjectControl(
    #[props(default)] parts_query: Option<PartsQuery>,
    #[props(default)] on_browse_parts: Option<EventHandler<()>>,
) -> Element {
    let store = use_app_store();
    let adapter = use_context::<SelectionAdapter>();
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let layout_state = bundle.layout_state;
    let interaction = bundle.input.interaction();
    let dock = use_dock_objects_inputs(parts_query, on_browse_parts);

    let runtime = store.runtime();
    let workspace = store.workspace;
    let Some(snapshot) = store.accepted_snapshot() else {
        return rsx! {};
    };
    let Some(scope) = store.scope.read().clone() else {
        return rsx! {};
    };
    let add_owner = LayoutOwnerIdentity {
        scope: Some(scope),
        token: Some(snapshot.token),
        revision: Some(snapshot.document.revision),
        workspace: Workspace::Pcb,
    };
    let add_is_current = pcb_add_layout_owner_is_current(&runtime, workspace, &add_owner);
    let assembly_3d = layout_state.assembly_3d();
    let on_select = pcb_add_outline_select_handler(
        runtime.clone(),
        workspace,
        add_owner.clone(),
        assembly_3d,
        dock.on_select,
    );
    let mut matrix_setup = bundle.matrix_setup.clone();
    matrix_setup.can_open =
        add_is_current && matrix_setup.projection.is_none() && interaction.current().is_none();
    matrix_setup.on_open = pcb_add_layout_open_handler(
        runtime,
        workspace,
        add_owner,
        assembly_3d,
        matrix_setup.on_open,
    );

    rsx! {
        div {
            Objects {
                selected_context: adapter.selected_context,
                on_select,
                on_navigate: dock.on_navigate,
                on_nudge: dock.on_nudge,
                matrix_setup: Some(matrix_setup),
                pair_created: None,
                on_place_component: Some(bundle.part_placement.on_place_component),
                layout_target: Some(bundle.layout_target),
                parts_query: Some(dock.query),
                on_browse_parts: dock.browse,
                placement_error: bundle.placement_error(),
                matrix_inspector: None,
                add_object_menu_open: None,
            }
        }
    }
}

fn pcb_add_layout_owner_is_current(
    runtime: &crate::runtime::Runtime,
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
    runtime: Rc<crate::runtime::Runtime>,
    mut workspace: Signal<Workspace>,
    owner: LayoutOwnerIdentity,
    mut assembly_3d: Signal<bool>,
    on_open: EventHandler<()>,
) -> EventHandler<()> {
    use_callback(move |()| {
        if pcb_add_layout_owner_is_current(&runtime, workspace, &owner) {
            workspace.set(Workspace::Layout);
            assembly_3d.set(false);
            on_open.call(());
        }
    })
}

fn pcb_add_outline_select_handler(
    runtime: Rc<crate::runtime::Runtime>,
    mut workspace: Signal<Workspace>,
    owner: LayoutOwnerIdentity,
    mut assembly_3d: Signal<bool>,
    on_select: EventHandler<TreeSelectRequest>,
) -> EventHandler<TreeSelectRequest> {
    use_callback(move |req: TreeSelectRequest| {
        let TreeContext::Outline { board_id } = &req.context else {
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

/// Inline matrix setup panel mounted inside the Setup Guide Layout step.
#[component]
pub fn GuideMatrixSetupPanel() -> Element {
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let matrix_setup = bundle.matrix_setup;
    let Some(mut projection) = matrix_setup.projection.clone() else {
        return rsx! {};
    };
    projection.can_cancel &= bundle.matrix_count > 0;
    rsx! {
        objects::MatrixSetup {
            projection,
            on_cancel: matrix_setup.on_cancel,
            on_create: matrix_setup.on_create,
        }
    }
}

/// Inline controller picker panel mounted inside the Setup Guide Wiring step.
#[component]
pub fn GuideControllerPickerPanel(#[props(default)] error: Option<String>) -> Element {
    let store = use_app_store();
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let parts_state = try_use_context::<PartsWorkspaceState>();
    let fallback_selected = use_signal(|| None);
    let selected = parts_state
        .map(PartsWorkspaceState::selected)
        .unwrap_or(fallback_selected);
    let Some(snapshot) = store.accepted_snapshot() else {
        return rsx! {};
    };
    let current_scope = store.scope.read().clone();
    let wiring_error = try_use_context::<boardstudio_web_ui_model::setup_guide::SetupWiringError>()
        .and_then(|slot| (slot.0)());
    rsx! {
        div {
            ControllerSetupPicker {
                snapshot,
                scope: current_scope,
                selected,
                on_place: bundle.part_placement.on_place_controller,
                enabled: bundle.part_placement.controller_placement_enabled,
                busy: (bundle.placement_bridge.busy)(),
                error: error.or(wiring_error).or_else(|| bundle.placement_error()),
            }
        }
    }
}
