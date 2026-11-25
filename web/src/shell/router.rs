//! Project-level context installation, Setup Guide composition, and exhaustive 7-arm
//! workspace router replacing `EditorSession` / `SessionMounts` / `WorkspaceOutlet`.
use super::actions::use_workbench_actions;
use super::command_palette;
use boardstudio_core::model::{HardwareTopology, HardwareTransport};
use boardstudio_web_case::workspace::{
    CaseGuideBasicsPanel, CaseGuideFullSettingsPanel, CaseWorkspace, use_case_workspace_state,
};
use boardstudio_web_layout::workspace::{
    ExportObjects, GuideControllerPickerPanel, GuideMatrixSetupPanel, LayoutWorkspace,
    PcbAddObjectControl, PcbCommandToolbar, use_layout_runtime_providers,
};
use boardstudio_web_parts::workspace::{PartsWorkspace, use_parts_workspace_state};
use boardstudio_web_pcb::{
    pcb_physical_setup::{
        ProjectSetupControls, use_physical_setup_provider, use_show_configured_board,
    },
    workspace::PcbWorkspace,
};
use boardstudio_web_ui_model::{
    Workspace,
    selection::SelectionAdapter,
    setup_guide::{SetupGuidePreferences, SetupGuidePreferencesSignal, SetupGuideStage},
    state::{
        ActiveSelectionKind, ActiveSvgSurface, Assembly3dMode, PreferenceStorageWarning,
        SetupGuideRequest, TreeCellAnchorSlot,
    },
    tree::{LayoutSelectionKind, OwnedTreeCellAnchor, visible_matrices},
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_navigation::use_canvas_navigation_state,
    canvas_surface::camera_commands,
    findings_inspector::use_finding_navigator,
    panels::{
        PanelMode, PanelSettings, PanelSide, RequestedWorkspacePanel, WorkspacePanelSettings,
        is_compact_viewport, use_panel_settings,
    },
    pcb_wiring::use_pcb_wiring_shared,
    ui::command::{Command, use_commands},
};
use boardstudio_web_workspaces::{
    ExportWorkspace, KeycapsWorkspace, KeymapWorkspace,
    setup::{SetupGuideControllerInput, SetupGuideFeaturePanels, use_setup_guide_controller},
    use_active_layer_provider,
};
use dioxus::prelude::*;
use std::{cell::RefCell, collections::HashSet, rc::Rc};

#[component]
pub(crate) fn Editor() -> Element {
    let store = use_app_store();
    let has_document =
        use_memo(move || store.scope.read().is_some() && store.snapshot_meta.read().is_some());
    if !has_document() {
        return rsx! {};
    }
    rsx! { WorkspaceRouter {} }
}

#[component]
fn WorkspaceRouter() -> Element {
    let store = use_app_store();
    let runtime = store.runtime();
    let adapter = use_context::<SelectionAdapter>();
    let pref_warning = use_context::<PreferenceStorageWarning>().0;
    let created_request = use_context::<Signal<Option<SetupGuideRequest>>>();
    let requested_workspace_panel = use_context::<RequestedWorkspacePanel>().0;

    // Project-scoped shared contexts (read directly by owning workspaces).
    let objects_panel_settings = use_panel_settings(PanelSide::Objects, pref_warning);
    let inspector_panel_settings = use_panel_settings(PanelSide::Inspector, pref_warning);
    let panel_settings = WorkspacePanelSettings {
        objects: objects_panel_settings,
        inspector: inspector_panel_settings,
    };
    use_context_provider(|| panel_settings);

    let active_svg = use_hook(|| ActiveSvgSurface(Rc::new(RefCell::new(None))));
    use_context_provider(|| active_svg.clone());
    boardstudio_web_ui_shared::layer_dock::use_layer_dock_provider();
    boardstudio_web_parts::parts::use_assembly_action_provider();
    let tree_cell_anchor =
        use_hook(|| TreeCellAnchorSlot(Rc::new(RefCell::new(None::<OwnedTreeCellAnchor>))));
    use_context_provider(|| tree_cell_anchor.clone());
    let active_selection_kind = ActiveSelectionKind(use_signal(|| LayoutSelectionKind::Part));
    use_context_provider(|| active_selection_kind);
    let assembly_3d = Assembly3dMode(use_signal(|| false));
    use_context_provider(|| assembly_3d);
    let guide_preferences =
        SetupGuidePreferencesSignal(use_signal(|| None::<SetupGuidePreferences>));
    use_context_provider(|| guide_preferences);
    let canvas_navigation = use_canvas_navigation_state();
    use_context_provider(|| canvas_navigation);

    let parts_state = use_parts_workspace_state();
    let case_state = use_case_workspace_state();
    let _active_layer = use_active_layer_provider();

    let active_workspace = (store.workspace)();
    let guide_wiring_active = guide_preferences
        .0
        .read()
        .as_ref()
        .is_some_and(|guide| guide.open);
    let shared_wiring = use_pcb_wiring_shared(
        runtime.clone(),
        guide_wiring_active
            || matches!(
                active_workspace,
                Workspace::Pcb | Workspace::Keymap | Workspace::Export
            ),
    );
    use_context_provider(|| shared_wiring);

    let layout_bundle = use_layout_runtime_providers();
    let actions = use_workbench_actions(
        store,
        adapter.clone(),
        panel_settings,
        &layout_bundle,
        parts_state,
    );
    let physical_setup = use_physical_setup_provider();
    let show_configured_board = use_show_configured_board();
    let _navigator = use_finding_navigator(adapter, actions, case_state.target_selection());

    // Setup Guide state & cross-workspace feature panels.
    let render_scope = store.scope.read().clone();
    let snapshot = store.accepted_snapshot();
    let matrix_count = snapshot
        .as_ref()
        .zip(render_scope.as_ref())
        .map(|(snap, scope)| {
            let resolved = store
                .resolved_document
                .read()
                .as_ref()
                .map(|doc| doc.0.clone())
                .unwrap_or_else(|| snap.document.clone());
            let board_parts: HashSet<&str> = resolved
                .boards
                .iter()
                .find(|board| board.id == scope.board_id)
                .into_iter()
                .flat_map(|board| board.part_ids.iter().map(String::as_str))
                .collect();
            visible_matrices(&resolved, &scope.board_id, &board_parts).len()
        })
        .unwrap_or(0);
    let hide_for_layout_overlay = layout_bundle.matrix_placement.placement.is_some()
        || layout_bundle.matrix_placement.busy
        || layout_bundle.mirrored_pair.form.is_some()
        || layout_bundle.mirrored_pair.placement.is_some();
    let hide_for_controller_picker = layout_bundle.part_placement.projection.is_some()
        || layout_bundle.part_placement.busy
        || layout_bundle.matrix_placement.placement.is_some()
        || layout_bundle.matrix_placement.busy
        || (active_workspace == Workspace::Parts
            && parts_state.query().read().trim() == "controller"
            && guide_preferences
                .0
                .read()
                .as_ref()
                .is_some_and(|prefs| prefs.current_stage == SetupGuideStage::Wiring));

    let guide_controller = use_setup_guide_controller(SetupGuideControllerInput {
        created_request,
        requested_workspace_panel,
        hide_for_layout_overlay,
        hide_for_controller_picker,
        has_matrix: layout_bundle.has_matrix,
        matrix_count,
        can_open_matrix_setup: layout_bundle.matrix_setup.can_open,
        placing_matrix: layout_bundle.matrix_placement.placement.is_some(),
        on_open_matrix_setup: layout_bundle.matrix_setup.on_open,
    });
    let physical_projection = (physical_setup.projection)();
    let guide = guide_controller.chrome_slots(SetupGuideFeaturePanels {
        project_controls: Some(rsx! { ProjectSetupControls {} }),
        matrix_setup: Some(rsx! { GuideMatrixSetupPanel {} }),
        case_basics: Some(rsx! { CaseGuideBasicsPanel {} }),
        full_case_settings_panel: Some(rsx! { CaseGuideFullSettingsPanel {} }),
        controller_picker: Some(rsx! { GuideControllerPickerPanel {} }),
        has_matrix: layout_bundle.has_matrix,
        on_open_matrix_setup: layout_bundle
            .matrix_setup
            .can_open
            .then_some(layout_bundle.matrix_setup.on_open),
        on_choose_controller: layout_bundle
            .can_choose_controller
            .then_some(layout_bundle.part_placement.on_choose_controller),
        hardware_split: physical_projection.topology == HardwareTopology::Split,
        hardware_wired: physical_projection.transport == HardwareTransport::Wired,
    });

    // Register shared Object palette commands, Layout 2D camera commands, and panel toggles.
    use_shell_commands(
        store,
        panel_settings,
        active_workspace,
        guide.active,
        (assembly_3d.0)(),
        layout_bundle.camera_actions,
        actions.select_tree,
    );

    let on_open_module_in_parts = use_callback(
        move |(scope, definition_id): (boardstudio_application::Scope, String)| {
            parts_state.select_mounted_module(scope, &definition_id);
        },
    );

    match active_workspace {
        Workspace::Layout => rsx! {
            LayoutWorkspace {
                guide,
                parts_query: Some(parts_state.query()),
                on_browse_parts: Some(actions.browse_parts),
            }
        },
        Workspace::Pcb => rsx! {
            PcbWorkspace {
                toolbar: Some(rsx! { PcbCommandToolbar {} }),
                objects_top_slot: Some(rsx! {
                    PcbAddObjectControl {
                        parts_query: Some(parts_state.query()),
                        on_browse_parts: Some(actions.browse_parts),
                    }
                }),
                on_open_module_in_parts: Some(on_open_module_in_parts),
                guide,
            }
        },
        Workspace::Parts => rsx! { PartsWorkspace { guide } },
        Workspace::Case => rsx! {
            CaseWorkspace {
                guide,
                on_show_configured_board: Some(show_configured_board),
            }
        },
        Workspace::Keymap => rsx! { KeymapWorkspace { guide } },
        Workspace::Keycaps => rsx! { KeycapsWorkspace { guide } },
        Workspace::Export => rsx! {
            ExportWorkspace {
                objects: Some(rsx! {
                    ExportObjects {
                        parts_query: Some(parts_state.query()),
                        on_browse_parts: Some(actions.browse_parts),
                    }
                }),
                guide,
            }
        },
    }
}

fn use_shell_commands(
    store: boardstudio_web_ui_model::AppStore,
    panels: WorkspacePanelSettings,
    active_workspace: Workspace,
    guide_active: bool,
    assembly_3d: bool,
    layout_camera: boardstudio_web_ui_shared::canvas_surface::CameraActions,
    on_select: EventHandler<boardstudio_web_ui_model::tree::TreeSelectRequest>,
) {
    let runtime = store.runtime();
    let render_scope = store.scope.read().clone();
    let token = (*store.snapshot_meta.read()).map(|meta| meta.token);
    let object_commands = use_memo(use_reactive(
        (&token, &render_scope, &active_workspace),
        move |(_, scope, workspace)| {
            let Some(scope) = scope else {
                return vec![];
            };
            let model = runtime.model();
            command_palette::editor_commands(&model, workspace, &scope, on_select)
        },
    ));
    let mut commands = object_commands();
    if active_workspace == Workspace::Layout && !assembly_3d {
        commands.extend(camera_commands(layout_camera));
    }
    let toggle_panel = |mut requested: Signal<bool>,
                        mut opposite: Signal<bool>,
                        mut settings: Signal<PanelSettings>| {
        if is_compact_viewport() {
            let was_open = requested();
            opposite.set(false);
            requested.set(!was_open);
        } else {
            let mut current = settings();
            current.mode = match current.mode {
                PanelMode::Pinned => PanelMode::Collapsed,
                PanelMode::Collapsed => PanelMode::Pinned,
            };
            settings.set(current);
        }
    };
    let objects_open = store.panels.objects_open;
    let inspect_open = store.panels.inspector_open;
    let toggle_objects =
        use_callback(move |()| toggle_panel(objects_open, inspect_open, panels.objects));
    let toggle_inspector =
        use_callback(move |()| toggle_panel(inspect_open, objects_open, panels.inspector));
    if !guide_active && active_workspace != Workspace::Export {
        commands.push(Command {
            group: "View",
            label: "Show/hide Objects".into(),
            reason: None,
            hint: None,
            on_select: toggle_objects,
        });
        commands.push(Command {
            group: "View",
            label: "Show/hide Inspector".into(),
            reason: None,
            hint: None,
            on_select: toggle_inspector,
        });
    }
    use_commands(commands);
}
