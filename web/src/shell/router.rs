//! Project-level context installation, Setup Guide composition, and exhaustive 7-arm
//! workspace router.
use super::actions::use_workbench_actions;
use boardstudio_application::{Lifecycle, Scope};
use boardstudio_core::model::{HardwareTopology, HardwareTransport};
use boardstudio_web_case::workspace::{
    CaseGuideBasicsPanel, CaseGuideFullSettingsPanel, CaseWorkspace, use_case_workspace_state,
};
use boardstudio_web_layout::workspace::{
    EmptyBoardCanvas, GuideControllerPickerPanel, GuideMatrixSetupPanel, LayoutWorkspace,
    use_layout_runtime_providers, use_pcb_toolbar_parts,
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
        ActiveSelectionKind, ActiveSvgSurface, Assembly3dMode, SetupGuideRequest,
        TreeCellAnchorSlot,
    },
    tree::{LayoutSelectionKind, OwnedTreeCellAnchor},
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_navigation::use_canvas_navigation_state, findings_inspector::use_finding_navigator,
    panels::RequestedWorkspacePanel, pcb_wiring::use_pcb_wiring_shared,
    workspace_chrome::ChromeGuideSlots,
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
    boardstudio_web_ui_shared::viewport_3d::sources::use_warm_3d_scope_lifetime(store.scope);
    let has_document =
        use_memo(move || store.scope.read().is_some() && store.snapshot_meta.read().is_some());
    if !has_document() {
        return rsx! {};
    }
    rsx! { WorkspaceRouter {} }
}

#[component]
fn WorkspaceRouter() -> Element {
    let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:workspace_switch");
    let store = use_app_store();
    let runtime = store.runtime();
    let prewarm_task = use_hook(|| Rc::new(std::cell::Cell::new(None::<dioxus::core::Task>)));
    use_effect({
        let runtime = runtime.clone();
        let workspace = store.workspace;
        let snapshot_meta = store.snapshot_meta;
        let scope_signal = store.scope;
        let instance_selection = store.instance_selection;
        let prewarm_task = prewarm_task.clone();
        move || {
            let active_workspace = workspace();
            let meta = snapshot_meta();
            let scope = scope_signal();
            if let Some(prev) = prewarm_task.take() {
                prev.cancel();
            }
            if active_workspace == Workspace::Case {
                return;
            }
            let (Some(meta), Some(scope)) = (meta, scope) else {
                return;
            };
            if runtime.with_model(|model| {
                model.lifecycle == Lifecycle::Closed
                    || model.gesture.is_some()
                    || model.display_preview.is_some()
            }) {
                return;
            }
            let runtime = runtime.clone();
            prewarm_task.set(Some(spawn(async move {
                boardstudio_web_runtime::platform::yield_for_paint().await;
                #[cfg(target_arch = "wasm32")]
                boardstudio_web_runtime::platform::sleep(250).await;
                if *(workspace.peek()) == Workspace::Case
                    || runtime.scope().as_ref() != Some(&scope)
                {
                    return;
                }
                let accepted = runtime.with_model(|model| {
                    if model.lifecycle == Lifecycle::Closed
                        || model.gesture.is_some()
                        || model.display_preview.is_some()
                    {
                        return None;
                    }
                    model
                        .accepted
                        .as_ref()
                        .filter(|accepted| {
                            accepted.token == meta.token
                                && accepted.session_epoch == meta.session_epoch
                                && accepted.document.revision == meta.revision
                        })
                        .cloned()
                });
                let Some(accepted) = accepted else {
                    return;
                };
                runtime.prewarm_mechanical_worker();
                let target_instance = boardstudio_web_ui_model::instance_selection::resolve(
                    &accepted.document,
                    accepted.session_epoch,
                    &scope.board_id,
                    instance_selection.0.peek().as_ref(),
                )
                .map(str::to_owned);
                let case_scope = Scope {
                    instance_id: target_instance,
                    ..scope.clone()
                };
                runtime
                    .prefetch_accepted_mechanical_settings(accepted.clone(), case_scope.clone())
                    .await;
                let still_live = *(workspace.peek()) != Workspace::Case
                    && runtime.with_model(|model| {
                        model.lifecycle != Lifecycle::Closed
                            && model.gesture.is_none()
                            && model.display_preview.is_none()
                            && model.accepted.as_ref().is_some_and(|live| {
                                live.token == accepted.token
                                    && live.session_epoch == accepted.session_epoch
                                    && live.document.revision == accepted.document.revision
                            })
                    });
                if !still_live {
                    return;
                }
                runtime.prefetch_pcb_preview(accepted, case_scope).await;
            })));
        }
    });
    use_drop({
        let prewarm_task = prewarm_task.clone();
        move || {
            if let Some(prev) = prewarm_task.take() {
                prev.cancel();
            }
        }
    });
    let adapter = use_context::<SelectionAdapter>();
    let created_request = use_context::<Signal<Option<SetupGuideRequest>>>();
    let requested_workspace_panel = use_context::<RequestedWorkspacePanel>().0;

    let active_svg = use_hook(|| ActiveSvgSurface(Rc::new(RefCell::new(None))));
    use_context_provider(|| active_svg.clone());
    boardstudio_web_ui_shared::layer_dock::use_layer_dock_provider();
    boardstudio_web_parts::parts::use_assembly_action_provider();
    let tree_cell_anchor =
        use_hook(|| TreeCellAnchorSlot(Rc::new(RefCell::new(None::<OwnedTreeCellAnchor>))));
    use_context_provider(|| tree_cell_anchor.clone());
    let active_selection_kind = ActiveSelectionKind(use_signal(LayoutSelectionKind::default));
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
    let actions = use_workbench_actions(store, adapter.clone(), &layout_bundle, parts_state);
    use_physical_setup_provider();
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
    let hardware = use_memo(move || {
        let document = store.document.read();
        let hardware = document.as_ref().and_then(|doc| doc.0.hardware.as_ref());
        let topology = hardware
            .map(|hardware| hardware.topology)
            .unwrap_or_default();
        let transport = hardware
            .map(|hardware| hardware.transport)
            .unwrap_or_default();
        (
            topology == HardwareTopology::Split,
            transport == HardwareTransport::Wired,
        )
    });
    let (hardware_split, hardware_wired) = hardware();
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
        hardware_split,
        hardware_wired,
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
        && layout_bundle.matrix_count == 0
        && layout_bundle.matrix_setup.projection.is_none()
        && !hide_for_layout_overlay
        && !hide_for_controller_picker
        && matches!(
            active_workspace,
            Workspace::Layout | Workspace::Pcb | Workspace::Keymap | Workspace::Keycaps
        )
        && !(assembly_3d.0)()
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

    match active_workspace {
        Workspace::Layout => rsx! { LayoutWorkspace { guide } },
        Workspace::Pcb => rsx! { PcbRoute { guide } },
        Workspace::Parts => rsx! { PartsWorkspace { guide } },
        Workspace::Case => rsx! { CaseWorkspace { guide } },
        Workspace::Keymap => rsx! { KeymapWorkspace { guide } },
        Workspace::Keycaps => rsx! { KeycapsWorkspace { guide } },
        Workspace::Export => rsx! { ExportWorkspace {} },
    }
}

#[component]
fn PcbRoute(guide: ChromeGuideSlots) -> Element {
    let (toolbar, toolbar_shelf, toolbar_shelf_open) = use_pcb_toolbar_parts(!guide.active);
    rsx! {
        PcbWorkspace {
            toolbar: Some(toolbar),
            toolbar_shelf,
            toolbar_shelf_open,
            guide,
        }
    }
}
