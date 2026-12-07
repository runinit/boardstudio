//! Project-level context installation, Setup Guide composition, and exhaustive 7-arm
//! workspace router.
use super::actions::use_workbench_actions;
use boardstudio_application::{AcceptedSnapshot, Lifecycle, Scope, SessionEpoch, SnapshotToken};
use boardstudio_model::model::{HardwareTopology, HardwareTransport};
use boardstudio_web_case::workspace::{
    CaseGuideBasicsPanel, CaseGuideFullSettingsPanel, CaseWorkspace, use_case_workspace_state,
};
use boardstudio_web_layout::workspace::{
    EmptyBoardCanvas, GuideMatrixSetupPanel, LayoutRuntimeHandle, LayoutWorkspace,
    use_layout_runtime_providers, use_pcb_toolbar_parts,
};
use boardstudio_web_parts::{
    parts::ControllerSetupPicker,
    workspace::{PartsWorkspace, PartsWorkspaceState, use_parts_workspace_state},
};
use boardstudio_web_pcb::{
    pcb_physical_setup::{ProjectSetupControls, use_physical_setup_provider},
    workspace::PcbWorkspace,
};
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_model::AppStore;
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
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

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

/// Inline controller picker panel mounted inside the Setup Guide Wiring step.
/// Composes Layout's runtime handle with Parts' controller picker at the page
/// shell so `boardstudio-web-layout` stays independent of `boardstudio-web-parts`.
#[component]
fn GuideControllerPickerPanel(#[props(default)] error: Option<String>) -> Element {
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
    let wiring_error = try_use_context::<SetupWiringError>().and_then(|slot| (slot.0)());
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

const INITIAL_IDLE_PREFETCH_DELAY_MS: u32 = 80;
const EDIT_IDLE_PREFETCH_DELAY_MS: u32 = 800;

#[derive(Clone, Debug, PartialEq, Eq)]
struct IdlePrefetchKey {
    session_epoch: SessionEpoch,
    revision: u64,
    document_id: String,
    board_id: String,
    instance_id: Option<String>,
}

impl IdlePrefetchKey {
    fn from_scope(session_epoch: SessionEpoch, revision: u64, case_scope: &Scope) -> Self {
        Self {
            session_epoch,
            revision,
            document_id: case_scope.document_id.clone(),
            board_id: case_scope.board_id.clone(),
            instance_id: case_scope.instance_id.clone(),
        }
    }

    fn same_location(&self, other: &Self) -> bool {
        self.session_epoch == other.session_epoch
            && self.document_id == other.document_id
            && self.board_id == other.board_id
            && self.instance_id == other.instance_id
    }
}

fn idle_prefetch_delay_ms(
    initial_location: &mut Option<IdlePrefetchKey>,
    next: &IdlePrefetchKey,
) -> u32 {
    match initial_location {
        Some(initial) if initial.same_location(next) => {
            if initial.revision == next.revision {
                INITIAL_IDLE_PREFETCH_DELAY_MS
            } else {
                EDIT_IDLE_PREFETCH_DELAY_MS
            }
        }
        _ => {
            *initial_location = Some(next.clone());
            INITIAL_IDLE_PREFETCH_DELAY_MS
        }
    }
}

/// Preserve elapsed dwell time across tab switches that share the same
/// `IdlePrefetchKey` so rapid non-Case navigation does not starve the 80 ms
/// idle prefetch timer, while still cancelling each delayed task on workspace
/// change.
fn remaining_idle_prefetch_delay_ms(
    armed_at: &mut Option<(IdlePrefetchKey, f64)>,
    key: &IdlePrefetchKey,
    target_delay_ms: u32,
    now_ms: f64,
) -> u32 {
    if now_ms < 0.0 {
        return target_delay_ms;
    }
    match armed_at {
        Some((armed_key, start_ms)) if armed_key == key && now_ms >= *start_ms => {
            let elapsed = (now_ms - *start_ms).max(0.0).floor() as u32;
            target_delay_ms.saturating_sub(elapsed)
        }
        _ => {
            *armed_at = Some((key.clone(), now_ms));
            target_delay_ms
        }
    }
}

fn should_skip_idle_prefetch(
    prefetched: Option<&IdlePrefetchKey>,
    key: &IdlePrefetchKey,
    runtime_cached: bool,
) -> bool {
    prefetched == Some(key) || runtime_cached
}

fn resolve_idle_prefetch_target(
    runtime: &boardstudio_web_runtime::runtime::Runtime,
    token: SnapshotToken,
    session_epoch: SessionEpoch,
    revision: u64,
    scope: &Scope,
    instance_selection: boardstudio_web_ui_model::state::InstanceSelection,
) -> Option<(AcceptedSnapshot, Scope, IdlePrefetchKey)> {
    let accepted = runtime.with_model(|model| {
        if model.lifecycle != Lifecycle::Ready
            || model.gesture.is_some()
            || model.display_preview.is_some()
        {
            return None;
        }
        model
            .accepted
            .as_ref()
            .filter(|accepted| {
                accepted.token == token
                    && accepted.session_epoch == session_epoch
                    && accepted.document.revision == revision
            })
            .cloned()
    })?;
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
    let key = IdlePrefetchKey::from_scope(
        accepted.session_epoch,
        accepted.document.revision,
        &case_scope,
    );
    Some((accepted, case_scope, key))
}

fn idle_prefetch_still_live(
    runtime: &boardstudio_web_runtime::runtime::Runtime,
    workspace: Signal<Workspace>,
    assembly_3d: Assembly3dMode,
    accepted: &AcceptedSnapshot,
) -> bool {
    *(workspace.peek()) != Workspace::Case
        && !*(assembly_3d.0.peek())
        && runtime.with_model(|model| {
            model.lifecycle == Lifecycle::Ready
                && model.gesture.is_none()
                && model.display_preview.is_none()
                && model.accepted.as_ref().is_some_and(|live| {
                    live.token == accepted.token
                        && live.session_epoch == accepted.session_epoch
                        && live.document.revision == accepted.document.revision
                })
        })
}

#[cfg(target_arch = "wasm32")]
fn use_project_prewarm(store: AppStore) {
    let runtime = store.runtime();
    let epoch = use_memo(move || {
        if *store.lifecycle.read() != Lifecycle::Ready {
            return None;
        }
        (store.snapshot_meta)().map(|meta| meta.session_epoch)
    });
    let scratch_task = use_hook(|| Rc::new(Cell::new(None::<dioxus::core::Task>)));
    use_effect({
        let scratch_task = scratch_task.clone();
        move || {
            if let Some(task) = scratch_task.take() {
                task.cancel();
            }
            let Some(epoch) = epoch() else { return };
            let current_runtime = runtime.clone();
            let still_live = move || {
                current_runtime.with_model(|model| {
                    model.lifecycle == Lifecycle::Ready
                        && model
                            .accepted
                            .as_ref()
                            .is_some_and(|accepted| accepted.session_epoch == epoch)
                })
            };
            if !still_live() {
                return;
            }
            runtime.prewarm_mechanical_worker();
            // Shader warm-up belongs to the project, so the workspace effect
            // below can cancel its idle work without interrupting these steps.
            // Sleep briefly after first paint so an immediate Layout → PCB
            // navigation is never hit by step 0 (`renderer_new` / shader compile),
            // while warm-up still finishes across subsequent tabs before Case.
            scratch_task.set(Some(spawn(async move {
                futures_util::future::join(
                    boardstudio_web_host::renderer_host::prewarm_renderer_module(),
                    boardstudio_web_runtime::platform::yield_for_paint(),
                )
                .await;
                boardstudio_web_runtime::platform::sleep(80).await;
                boardstudio_web_host::renderer_host::prewarm_scratch_canvas_while(still_live).await;
            })));
        }
    });
    use_drop(move || {
        if let Some(task) = scratch_task.take() {
            task.cancel();
        }
    });
}

#[component]
fn WorkspaceRouter() -> Element {
    let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:workspace_switch");
    let store = use_app_store();
    let runtime = store.runtime();
    #[cfg(target_arch = "wasm32")]
    use_project_prewarm(store);
    let assembly_3d = Assembly3dMode(use_signal(|| false));
    use_context_provider(|| assembly_3d);
    let prewarm_task = use_hook(|| Rc::new(Cell::new(None::<dioxus::core::Task>)));
    let prefetched_key = use_hook(|| Rc::new(RefCell::new(None::<IdlePrefetchKey>)));
    let initial_prefetch_location = use_hook(|| Rc::new(RefCell::new(None::<IdlePrefetchKey>)));
    let armed_at = use_hook(|| Rc::new(RefCell::new(None::<(IdlePrefetchKey, f64)>)));
    use_effect({
        let runtime = runtime.clone();
        let workspace = store.workspace;
        let snapshot_meta = store.snapshot_meta;
        let scope_signal = store.scope;
        let instance_selection = store.instance_selection;
        let prewarm_task = prewarm_task.clone();
        let prefetched_key = prefetched_key.clone();
        let initial_prefetch_location = initial_prefetch_location.clone();
        let armed_at = armed_at.clone();
        move || {
            let active_workspace = workspace();
            let in_assembly_3d = (assembly_3d.0)();
            let meta = snapshot_meta();
            let scope = scope_signal();
            if let Some(prev) = prewarm_task.take() {
                prev.cancel();
            }
            if active_workspace == Workspace::Case
                || in_assembly_3d
                || *store.lifecycle.read() != Lifecycle::Ready
            {
                return;
            }
            let (Some(meta), Some(scope)) = (meta, scope) else {
                return;
            };
            let Some((_, _, initial_key)) = resolve_idle_prefetch_target(
                &runtime,
                meta.token,
                meta.session_epoch,
                meta.revision,
                &scope,
                instance_selection,
            ) else {
                return;
            };
            let target_delay_ms =
                idle_prefetch_delay_ms(&mut initial_prefetch_location.borrow_mut(), &initial_key);
            let delay_ms = remaining_idle_prefetch_delay_ms(
                &mut armed_at.borrow_mut(),
                &initial_key,
                target_delay_ms,
                boardstudio_web_runtime::perf::now(),
            );
            // Only do the O(1) key comparison synchronously before paint; avoid
            // calling `has_cached_case_prefetch` (which can compute
            // `pcb_preview_fingerprint` on a cache miss) until after paint.
            #[cfg(target_arch = "wasm32")]
            let needs_scratch = !boardstudio_web_host::renderer_host::has_parked_scratch_canvas();
            #[cfg(not(target_arch = "wasm32"))]
            let needs_scratch = false;
            if should_skip_idle_prefetch(prefetched_key.borrow().as_ref(), &initial_key, false)
                && !needs_scratch
            {
                return;
            }
            let runtime = runtime.clone();
            let prefetched_key = prefetched_key.clone();
            prewarm_task.set(Some(spawn(async move {
                boardstudio_web_runtime::platform::yield_for_paint().await;
                #[cfg(target_arch = "wasm32")]
                if delay_ms > 0 {
                    boardstudio_web_runtime::platform::sleep(delay_ms).await;
                }
                #[cfg(not(target_arch = "wasm32"))]
                let _ = delay_ms;
                if *(workspace.peek()) == Workspace::Case
                    || *(assembly_3d.0.peek())
                    || runtime.scope().as_ref() != Some(&scope)
                {
                    return;
                }
                let Some((accepted, case_scope, key)) = resolve_idle_prefetch_target(
                    &runtime,
                    meta.token,
                    meta.session_epoch,
                    meta.revision,
                    &scope,
                    instance_selection,
                ) else {
                    return;
                };
                // Navigation can invalidate this work before the effect cancels it.
                let still_live = || {
                    *workspace.peek() == active_workspace
                        && runtime.scope().as_ref() == Some(&scope)
                        && idle_prefetch_still_live(&runtime, workspace, assembly_3d, &accepted)
                };
                let prefetch = !should_skip_idle_prefetch(
                    prefetched_key.borrow().as_ref(),
                    &key,
                    runtime.has_cached_case_prefetch(&accepted, &case_scope),
                );
                if prefetch {
                    runtime.prewarm_case_preview_worker(&case_scope);
                }
                futures_util::future::join(
                    async {
                        if prefetch {
                            runtime
                                .prefetch_pcb_preview(accepted.clone(), case_scope.clone())
                                .await;
                        }
                    },
                    async {
                        if prefetch {
                            runtime
                                .prefetch_accepted_mechanical_settings(
                                    accepted.clone(),
                                    case_scope.clone(),
                                )
                                .await;
                        }
                        #[cfg(target_arch = "wasm32")]
                        runtime
                            .prewarm_case_preview_helper(&accepted, &case_scope, still_live)
                            .await;
                    },
                )
                .await;
                if still_live()
                    && boardstudio_web_runtime::captured_case::try_resolved_mechanical_cached(
                        &accepted,
                        &case_scope,
                    )
                    .is_some()
                {
                    *prefetched_key.borrow_mut() = Some(key);
                }
                // After Case or another 3D view consumes the project's initial
                // scratch canvas, returning to a 2D tab (e.g. Parts → Layout)
                // warms a replacement so the next 3D toggle (Layout 2D → 3D)
                // avoids a cold renderer + supersample allocation.
                #[cfg(target_arch = "wasm32")]
                if still_live() && !boardstudio_web_host::renderer_host::has_parked_scratch_canvas()
                {
                    boardstudio_web_host::renderer_host::prewarm_scratch_canvas_while(still_live)
                        .await;
                }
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
    let guide_preferences =
        SetupGuidePreferencesSignal(use_signal(|| None::<SetupGuidePreferences>));
    use_context_provider(|| guide_preferences);
    let setup_wiring_error = SetupWiringError(use_signal(|| None::<String>));
    use_context_provider(|| setup_wiring_error);
    let canvas_navigation = use_canvas_navigation_state();
    use_context_provider(|| canvas_navigation);
    let export_return_handoff = use_signal(|| {
        None::<(
            boardstudio_web_ui_model::handoffs::ExportReturnRow,
            Option<Workspace>,
        )>
    });
    use_context_provider(|| export_return_handoff);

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

#[cfg(test)]
mod tests {
    use super::*;

    fn test_scope(
        session_epoch: SessionEpoch,
        scope_epoch: u64,
        board_id: &str,
        instance_id: Option<&str>,
    ) -> Scope {
        Scope {
            session_epoch,
            scope_epoch,
            document_id: "doc-1".into(),
            board_id: board_id.into(),
            instance_id: instance_id.map(str::to_owned),
        }
    }

    #[test]
    fn idle_prefetch_key_deduplicates_across_scope_epochs_only() {
        let base = test_scope(SessionEpoch(1), 0, "board-a", Some("left"));
        let key = IdlePrefetchKey::from_scope(SessionEpoch(1), 4, &base);
        let revisited = test_scope(SessionEpoch(1), 9, "board-a", Some("left"));
        let revisited_key = IdlePrefetchKey::from_scope(SessionEpoch(1), 4, &revisited);
        assert!(should_skip_idle_prefetch(Some(&key), &revisited_key, false));

        let next_revision = IdlePrefetchKey::from_scope(SessionEpoch(1), 5, &base);
        let next_epoch = IdlePrefetchKey::from_scope(SessionEpoch(2), 4, &base);
        let other_half = IdlePrefetchKey::from_scope(
            SessionEpoch(1),
            4,
            &test_scope(SessionEpoch(1), 0, "board-a", Some("right")),
        );
        for changed in [next_revision, next_epoch, other_half] {
            assert!(!should_skip_idle_prefetch(Some(&key), &changed, false));
            assert!(should_skip_idle_prefetch(Some(&key), &changed, true));
        }
        assert!(!should_skip_idle_prefetch(None, &key, false));
        assert!(should_skip_idle_prefetch(None, &key, true));
    }

    #[test]
    fn idle_prefetch_uses_long_debounce_for_edits_and_short_for_open_or_scope_change() {
        let base = test_scope(SessionEpoch(1), 0, "board-a", Some("left"));
        let open_key = IdlePrefetchKey::from_scope(SessionEpoch(1), 1, &base);
        let edit_key = IdlePrefetchKey::from_scope(SessionEpoch(1), 2, &base);
        let edit_key_2 = IdlePrefetchKey::from_scope(SessionEpoch(1), 3, &base);
        let other_half = IdlePrefetchKey::from_scope(
            SessionEpoch(1),
            3,
            &test_scope(SessionEpoch(1), 1, "board-a", Some("right")),
        );
        let next_project = IdlePrefetchKey::from_scope(
            SessionEpoch(2),
            1,
            &test_scope(SessionEpoch(2), 0, "board-a", Some("left")),
        );
        let mut initial = None;
        assert_eq!(
            idle_prefetch_delay_ms(&mut initial, &open_key),
            INITIAL_IDLE_PREFETCH_DELAY_MS
        );
        // Tab switch at initial revision stays fast.
        assert_eq!(
            idle_prefetch_delay_ms(&mut initial, &open_key),
            INITIAL_IDLE_PREFETCH_DELAY_MS
        );
        // Revision-only edits use the longer debounce, even across tab switches.
        assert_eq!(
            idle_prefetch_delay_ms(&mut initial, &edit_key),
            EDIT_IDLE_PREFETCH_DELAY_MS
        );
        assert_eq!(
            idle_prefetch_delay_ms(&mut initial, &edit_key),
            EDIT_IDLE_PREFETCH_DELAY_MS
        );
        assert_eq!(
            idle_prefetch_delay_ms(&mut initial, &edit_key_2),
            EDIT_IDLE_PREFETCH_DELAY_MS
        );
        // Switching physical half or project resets to fast initial prefetch.
        assert_eq!(
            idle_prefetch_delay_ms(&mut initial, &other_half),
            INITIAL_IDLE_PREFETCH_DELAY_MS
        );
        assert_eq!(
            idle_prefetch_delay_ms(&mut initial, &next_project),
            INITIAL_IDLE_PREFETCH_DELAY_MS
        );
    }

    #[test]
    fn idle_prefetch_remaining_delay_preserves_elapsed_across_tab_switches() {
        let scope = Scope {
            document_id: "doc".into(),
            board_id: "main".into(),
            instance_id: None,
            session_epoch: SessionEpoch(1),
            scope_epoch: 1,
        };
        let key_a = IdlePrefetchKey::from_scope(SessionEpoch(1), 1, &scope);
        let key_b = IdlePrefetchKey::from_scope(SessionEpoch(1), 2, &scope);
        let mut armed = None;
        assert_eq!(
            remaining_idle_prefetch_delay_ms(&mut armed, &key_a, 80, 100.0),
            80
        );
        assert_eq!(
            remaining_idle_prefetch_delay_ms(&mut armed, &key_a, 80, 145.0),
            35
        );
        assert_eq!(
            remaining_idle_prefetch_delay_ms(&mut armed, &key_a, 80, 190.0),
            0
        );
        // Key change resets the clock.
        assert_eq!(
            remaining_idle_prefetch_delay_ms(&mut armed, &key_b, 80, 200.0),
            80
        );
    }
}
