//! Project-level context installation, Setup Guide composition, and exhaustive 7-arm
//! workspace router.
use super::actions::use_workbench_actions;
use super::command_palette;
use boardstudio_core::model::{HardwareTopology, HardwareTransport};
use boardstudio_web_case::workspace::{
    CaseGuideBasicsPanel, CaseGuideFullSettingsPanel, CaseWorkspace, use_case_workspace_state,
};
use boardstudio_web_layout::workspace::{
    EmptyBoardCanvas, ExportObjects, GuideControllerPickerPanel, GuideMatrixSetupPanel,
    LayoutWorkspace, PcbAddObjectControl, PcbCommandToolbar, use_layout_runtime_providers,
};
use boardstudio_web_parts::workspace::{PartsWorkspace, use_parts_workspace_state};
use boardstudio_web_pcb::{
    pcb_physical_setup::{ProjectSetupControls, use_physical_setup_provider},
    workspace::PcbWorkspace,
};
use boardstudio_web_ui_model::{
    Workspace,
    selection::SelectionAdapter,
    setup_guide::{
        SetupGuidePreferences, SetupGuidePreferencesSignal, SetupGuideStage, SetupWiringError,
    },
    state::{
        ActiveSelectionKind, ActiveSvgSurface, Assembly3dMode, PreferenceStorageWarning,
        SetupGuideRequest, TreeCellAnchorSlot,
    },
    tree::{LayoutSelectionKind, OwnedTreeCellAnchor},
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_navigation::use_canvas_navigation_state,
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
    setup::{SetupGuideChromeInput, use_setup_guide_chrome},
    use_active_layer_provider,
};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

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
    let setup_wiring_error = SetupWiringError(use_signal(|| None::<String>));
    use_context_provider(|| setup_wiring_error);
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
    let _navigator = use_finding_navigator(adapter, actions, case_state.target_selection());

    // Setup Guide state & cross-workspace feature panels.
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
    let physical_projection = (physical_setup.projection)();
    let mut guide = use_setup_guide_chrome(SetupGuideChromeInput {
        created_request,
        requested_workspace_panel,
        hide_for_layout_overlay,
        hide_for_controller_picker,
        matrix_count: layout_bundle.matrix_count,
        can_open_matrix_setup: layout_bundle.matrix_setup.can_open,
        placing_matrix: layout_bundle.matrix_placement.placement.is_some()
            || layout_bundle.matrix_placement.busy,
        on_open_matrix_setup: layout_bundle.matrix_setup.on_open,
        project_controls: Some(rsx! { ProjectSetupControls {} }),
        matrix_setup: layout_bundle
            .matrix_setup
            .projection
            .is_some()
            .then(|| rsx! { GuideMatrixSetupPanel {} }),
        case_basics: Some(rsx! { CaseGuideBasicsPanel {} }),
        full_case_settings_panel: Some(rsx! { CaseGuideFullSettingsPanel {} }),
        controller_picker: Some(rsx! { GuideControllerPickerPanel {} }),
        on_choose_controller: layout_bundle
            .part_placement
            .controller_placement_enabled
            .then_some(layout_bundle.part_placement.on_choose_controller),
        hardware_split: physical_projection.topology == HardwareTopology::Split,
        hardware_wired: physical_projection.transport == HardwareTransport::Wired,
    });
    let on_empty_board_matrix = {
        let mut ws = store.workspace;
        let mut a3d = assembly_3d.0;
        let open_matrix = layout_bundle.matrix_setup.on_open;
        use_callback(move |()| {
            ws.set(Workspace::Layout);
            a3d.set(false);
            open_matrix.call(());
        })
    };
    if !guide.active
        && matches!(
            active_workspace,
            Workspace::Layout | Workspace::Pcb | Workspace::Keymap | Workspace::Keycaps
        )
        && !(assembly_3d.0)()
        && layout_bundle.matrix_count == 0
        && layout_bundle.matrix_setup.projection.is_none()
        && !hide_for_layout_overlay
        && !hide_for_controller_picker
        && let Some(snap) = store.accepted_snapshot()
    {
        let doc = store.resolved_document_or(&snap);
        let board_id = runtime.model().active_board_id;
        let has_parts =
            !boardstudio_web_ui_model::tree::board_visible_parts(&doc, &board_id).is_empty();
        let has_contours = snap
            .scene
            .board_contours
            .iter()
            .any(|c| c.board_id == board_id && !c.contours.is_empty());
        if !has_parts && !has_contours {
            guide.empty_board = Some(rsx! {
                EmptyBoardCanvas {
                    revision: snap.document.revision,
                    on_matrix: on_empty_board_matrix,
                    on_parts: actions.browse_parts,
                }
            });
        }
    }

    // Register shared Object palette commands and panel toggles.
    use_shell_commands(
        store,
        panel_settings,
        active_workspace,
        guide.active,
        actions.select_tree,
    );

    match active_workspace {
        Workspace::Layout => rsx! { LayoutWorkspace { guide } },
        Workspace::Pcb => rsx! {
            PcbWorkspace {
                toolbar: Some(rsx! { PcbCommandToolbar {} }),
                objects: Some(rsx! { PcbAddObjectControl {} }),
                guide,
            }
        },
        Workspace::Parts => rsx! { PartsWorkspace { guide } },
        Workspace::Case => rsx! { CaseWorkspace { guide } },
        Workspace::Keymap => rsx! { KeymapWorkspace { guide } },
        Workspace::Keycaps => rsx! { KeycapsWorkspace { guide } },
        Workspace::Export => rsx! {
            ExportWorkspace {
                objects: Some(rsx! { ExportObjects {} }),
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
    on_select: EventHandler<boardstudio_web_ui_model::tree::TreeSelectRequest>,
) {
    let runtime = store.runtime();
    let render_scope = store.scope.read().clone();
    let token = (*store.snapshot_meta.read()).map(|meta| meta.token);
    let has_editor_commands = matches!(
        active_workspace,
        Workspace::Layout
            | Workspace::Pcb
            | Workspace::Keycaps
            | Workspace::Keymap
            | Workspace::Case
    );
    let object_commands = use_memo(use_reactive(
        (&token, &render_scope, &has_editor_commands),
        move |(_, scope, has_commands)| {
            let Some(scope) = scope else {
                return vec![];
            };
            let model = runtime.model();
            let resolved = store.resolved_document.read().as_ref().map(|d| d.0.clone());
            command_palette::editor_commands(&model, resolved, has_commands, &scope, on_select)
        },
    ));
    let mut commands = object_commands();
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
