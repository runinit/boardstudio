//! Case scene admission, selection, display preferences, and edit gestures.

mod gesture;
mod placement_draft;
mod placement_session;
mod selection;
use gesture::{CaseDrag, CaseGestureContext, handle_case_gesture, retire_drag};
pub(crate) use placement_draft::{
    PlacementDraftController, PlacementDraftSession, use_placement_draft_controller,
};
pub use selection::CaseSelection;

use crate::case_live_preview::{
    LiveCallout, PlacementLiveCache, build_placement_live_frame, placement_proxy_ids,
};
use boardstudio_web_host::renderer_host::LivePreviewBuffers;

use crate::case_preview::NativePreviewSnapshot;
use crate::mechanical_settings::{self, MechanicalSettingsState, is_gasket_layer};
use crate::parametric_preview::CaseParametricPreviewController;
use crate::runtime::{CadScene, Runtime};
use crate::shared_viewer::{
    CaseDisplay, CaseViewerSource, CompanionHalfSource, ScopedDisplayChange, ScopedViewerSignal,
    TransientView, ViewerFocusRequest, ViewerHandle, ViewerIdentity, ViewerSignalKind, Viewport3D,
    Viewport3dControlBridge, ViewportSource,
};
use crate::{InstanceSelection, ResolvedAppearance, selection::SelectionAdapter};
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementItem;
use boardstudio_model::model::MechanicalAssembly;
use boardstudio_web_ui_model::{
    ScopedOwner,
    store::{PtrRc, SnapshotMeta},
    use_app_store,
};
use boardstudio_web_ui_shared::dom::{DomEventListener, on_escape_key};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertDescription, AlertVariant},
    button::{Button, ButtonVariant},
};
use dioxus::prelude::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn resolve_placement_priority_message(
    placement_session: Option<&PlacementDraftSession>,
    placement_error: Option<String>,
) -> Option<String> {
    placement_session
        .and_then(|session| session.stale.as_ref().map(|reason| reason.message.clone()))
        .or(placement_error)
}

/// Whether a retained parametric overlay is superseded by the settled exact scene.
///
/// An active scrub overlay is never superseded by the pre-commit exact scene of
/// the same token (that would freeze the canvas on every tick); a post-commit
/// rekeyed overlay yields cleanly once the new revision's exact scene lands.
fn is_overlay_superseded(
    exact_scene: Option<&Rc<CadScene>>,
    overlay: &CadScene,
    scrub_active: bool,
) -> bool {
    !scrub_active
        && exact_scene.is_some_and(|exact| {
            exact.is_exact()
                && exact.token == overlay.token
                && exact.scope.same_location(&overlay.scope)
        })
}

#[derive(Clone)]
struct CaseKeycapsSource {
    scope: Scope,
    token: SnapshotToken,
    revision: u64,
    content_fingerprint: [u8; 32],
    // Only exact prepared bodies enter the fit resolver. Their content is
    // comparable across accepted revisions.
    exact: Option<Rc<crate::runtime::CadScene>>,
}

impl PartialEq for CaseKeycapsSource {
    fn eq(&self, other: &Self) -> bool {
        // Intentionally ignore `token` and `revision` so unrelated document
        // revisions with the same keycap fingerprint do not re-trigger
        // `resolve_case_keycaps_preview`.
        self.scope == other.scope
            && self.content_fingerprint == other.content_fingerprint
            && match (&self.exact, &other.exact) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a.prepared.bodies == b.prepared.bodies,
                (None, None) => true,
                _ => false,
            }
    }
}

fn use_case_keycaps(
    runtime: Rc<Runtime>,
    scope: &Scope,
    exact: Option<Rc<CadScene>>,
    enabled: bool,
) -> (Option<Rc<crate::runtime::KeycapsCadPreview>>, Element) {
    let store = use_app_store();
    let snapshot_meta = (store.snapshot_meta)();
    let source_meta = use_memo(use_reactive((&snapshot_meta, scope, &enabled), {
        let runtime = runtime.clone();
        move |(snapshot_meta, scope, enabled)| {
            if !enabled {
                return None;
            }
            let meta = snapshot_meta?;
            let accepted = runtime.with_model(|model| model.accepted.clone())?;
            if !ScopedOwner::new(scope.clone(), meta.token, meta.revision).is_current(
                runtime.scope().as_ref(),
                Some(&accepted),
                None,
            ) {
                return None;
            }
            let fingerprint = runtime.cached_keycaps_input_fingerprint(&accepted, &scope)?;
            Some((accepted.token, accepted.document.revision, fingerprint))
        }
    }))();
    let source = source_meta.map(|(token, revision, content_fingerprint)| CaseKeycapsSource {
        scope: scope.clone(),
        token,
        revision,
        content_fingerprint,
        exact,
    });
    let mut retry = use_signal(|| 0_u64);
    let resolved = use_memo(use_reactive((&source, &retry()), {
        let runtime = runtime.clone();
        move |(source, _retry)| {
            source.map(|source| {
                runtime.resolve_case_keycaps_preview(source.scope, source.token, source.revision)
            })
        }
    }));
    let (input, resolve_error) = match resolved.read().as_ref() {
        Some(Ok(fit))
            if !fit.specs.is_empty()
                && !fit.findings.iter().any(|finding| {
                    finding.severity == boardstudio_model::model::Severity::Error
                }) =>
        {
            let input =
                source_meta.map(|(token, revision, _)| crate::runtime::KeycapsPreviewInput {
                    scope: scope.clone(),
                    token,
                    revision,
                    specs: fit.specs.clone(),
                });
            (input, None)
        }
        Some(Ok(_)) | None => (None, None),
        Some(Err(error)) => (None, Some(error.clone())),
    };
    let keycaps =
        boardstudio_web_ui_shared::viewport_3d::sources::use_keycaps_cad_preview(runtime, input);
    let keycaps_retry = keycaps.retry;
    let error = resolve_error.or(keycaps.error);
    let feedback = rsx! {
        if source.is_some() && keycaps.pending { p { role: "status", "Generating keycap CAD…" } }
        if let Some(error) = error {
            Alert { variant: AlertVariant::Destructive,
                AlertDescription { "Keycap preview failed: {error}" }
                Button { variant: ButtonVariant::Secondary,
                    class: "max-[960px]:min-h-11 [@media(pointer:coarse)]:min-h-11",
                    onclick: move |_| { retry += 1; keycaps_retry.call(()); }, "Retry keycaps" }
            }
        }
    };
    (keycaps.preview, feedback)
}
#[derive(Clone, PartialEq)]
pub(crate) struct CaseViewportSource {
    pub scope: Scope,
    pub displayed_scene: Option<Rc<CadScene>>,
    pub exact_scene: Option<Rc<CadScene>>,
    pub preview: Option<Rc<NativePreviewSnapshot>>,
}

#[derive(PartialEq)]
struct CaseSceneInputs {
    retained: Option<Rc<CadScene>>,
    current: bool,
    draft: Option<(ScopedOwner, PtrRc<MechanicalAssembly>)>,
}

struct CaseScenes {
    displayed: Option<Rc<CadScene>>,
    exact: Option<Rc<CadScene>>,
}

#[cfg(test)]
thread_local! {
    pub(crate) static SCENE_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static STAGE_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn use_case_scenes(
    runtime: &Rc<Runtime>,
    scope: Option<&Scope>,
    retained: Option<Rc<CadScene>>,
    live_preview: bool,
    allow_draft_over_stale: bool,
    mechanical: Option<(&ScopedOwner, &Rc<MechanicalAssembly>)>,
) -> (Option<Rc<CadScene>>, Option<Rc<CadScene>>) {
    let owner = runtime.with_model(|model| {
        let scope = scope?;
        model
            .accepted
            .as_ref()
            .map(|snapshot| ScopedOwner::capture(snapshot, scope.clone()))
    });
    let retained = retained.filter(|scene| scene.is_exact() && Some(&scene.scope) == scope);
    let current = retained.as_ref().is_some_and(|scene| {
        owner.as_ref().is_some_and(|owner| {
            owner.is_current(Some(&scene.scope), Some(&scene.snapshot), None)
                && scene.token == owner.token
        })
    });
    // Wait for the inspector's accepted assembly so a cold draft never starts
    // a second synchronous mechanical resolution on the viewport render path.
    // Hold a prior completed same-scope scene while the next worker preview is
    // settling, but fall back to the live draft if the edit is blocked or fails.
    let draft = mechanical
        .filter(|(settings_owner, assembly)| {
            !current
                && live_preview
                && (retained.is_none() || allow_draft_over_stale)
                && owner.as_ref() == Some(*settings_owner)
                && assembly.revision == settings_owner.revision
        })
        .map(|(owner, assembly)| (owner.clone(), PtrRc(assembly.clone())));
    let inputs = CaseSceneInputs {
        retained,
        current,
        draft,
    };
    // Keep one projection per effective input so repeated panel renders
    // preserve scene identity and the renderer can reuse its projection.
    let last = use_hook(|| Rc::new(RefCell::new(None::<(CaseSceneInputs, CaseScenes)>)));
    let mut last = last.borrow_mut();
    if let Some((previous, scenes)) = last.as_ref()
        && *previous == inputs
    {
        return (scenes.displayed.clone(), scenes.exact.clone());
    }
    let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:case_scene_build");
    #[cfg(test)]
    SCENE_BUILDS.with(|count| count.set(count.get() + 1));
    let draft = inputs.draft.as_ref().and_then(|(owner, _)| {
        if let Some((previous, scenes)) = last.as_ref()
            && previous.draft == inputs.draft
        {
            return scenes
                .displayed
                .as_ref()
                .filter(|scene| scene.is_fast_preview())
                .cloned();
        }
        build_draft_scene(runtime, owner)
    });
    let exact = inputs.retained.clone().filter(|_| inputs.current);
    let displayed = draft.or_else(|| inputs.retained.clone());
    *last = Some((
        inputs,
        CaseScenes {
            displayed: displayed.clone(),
            exact: exact.clone(),
        },
    ));
    (displayed, exact)
}

/// The mechanical worker's Tier 1 scene for the current owner; `None` keeps
/// the retained scene or the loading state until exact CAD arrives.
fn build_draft_scene(runtime: &Runtime, owner: &ScopedOwner) -> Option<Rc<CadScene>> {
    let snapshot = runtime.with_model(|model| model.accepted.clone())?;
    if !owner.is_current(runtime.scope().as_ref(), Some(&snapshot), None) {
        return None;
    }
    runtime.case_fast_preview(&owner.scope)
}

fn use_parametric_overlay(
    scope: &Scope,
    exact_scene: Option<&Rc<CadScene>>,
    accepted_revision: Option<u64>,
) -> Option<Rc<CadScene>> {
    let preview_ctl = try_use_context::<CaseParametricPreviewController>();
    let bridge = try_use_context::<Viewport3dControlBridge>();
    // Parametric slider overlay: the retained preview frame feeds projection
    // as a FastPreview scene (unkeyed, so the warm pool and its projection
    // cache stay clean) while roles, explosion groups, and layer labels ride
    // the shared prepared IR. A landed exact scene for the overlay token
    // supersedes it, so the settled scene swaps in with zero flash.
    let retained_preview = preview_ctl.and_then(|controller| controller.preview_scene());
    let scrub_active = preview_ctl.is_some_and(|controller| controller.scrub_active());
    let overlay_scene = retained_preview.as_ref().and_then(|retained| {
        let superseded = is_overlay_superseded(exact_scene, &retained.scene, scrub_active);
        (!superseded).then(|| retained.scene.clone())
    });
    // Parametric preview sync: scope moves cancel the scrub; an accepted
    // revision past the retained base re-keys the overlay (the commit path
    // already re-keys synchronously — this covers external advances); the
    // settled exact scene for the overlay token clears it with zero flash.
    // A failed commit already reverted in `committed`, so a lingering
    // retained-but-superseded frame can only be a settled truth.
    let overlay_key = retained_preview
        .as_ref()
        .map(|retained| (retained.scene.token, retained.base_revision));
    let settled_token = exact_scene.map(|scene| scene.token);
    use_effect(use_reactive(
        (scope, &accepted_revision, &settled_token, &overlay_key),
        move |(scope, accepted, settled, overlay_key)| {
            let (Some(controller), Some((_, base))) = (preview_ctl, overlay_key) else {
                return;
            };
            let overlay_scope = controller
                .preview_scene()
                .map(|retained| retained.scene.scope.clone());
            if overlay_scope
                .as_ref()
                .is_none_or(|current| *current != scope)
            {
                controller.cancel();
                return;
            }
            if accepted.is_some_and(|revision| revision != base) {
                controller.rekey();
            }
            let landed = controller
                .preview_scene()
                .is_some_and(|retained| Some(retained.scene.token) == settled);
            if landed && !controller.scrub_active() {
                controller.cancel();
            }
        },
    ));

    // Interactive quality during an active scrub: skip the 2x2 supersample
    // pass from the first preview tick until commit/cancel/settle returns it.
    // (`scrub_active` is read above before the overlay supersede check.)
    let interactive_bridge = bridge.clone();
    use_effect(use_reactive((&scrub_active,), move |(scrub_active,)| {
        if let Some(bridge) = interactive_bridge.as_ref() {
            bridge.set_interactive(scrub_active);
        }
    }));

    let drop_bridge = bridge;
    use_drop(move || {
        if let Some(preview) = preview_ctl {
            preview.cancel();
        }
        // Effects do not re-run after unmount, so clear the quality toggle
        // explicitly; the renderer would otherwise keep skipping supersample.
        if let Some(bridge) = drop_bridge.as_ref() {
            bridge.set_interactive(false);
        }
    });

    overlay_scene
}

// Track resting transient view while outside placement mode so toggling
// edit_mode restores pre-entry state accurately. The camera pose is captured
// live on entry (`PlacementDraftController::enter`), so camera moves never
// re-render this stage.
#[derive(Default)]
struct PlacementSyncState {
    last_edit_mode: Option<usize>,
    last_placement_active: bool,
    last_scope: Option<Scope>,
    escape_listener: Option<DomEventListener>,
}

impl PlacementSyncState {
    fn clear_and_unpress(
        sync: &RefCell<Self>,
        placement: Option<PlacementDraftController>,
        mut edit_mode: Signal<Option<usize>>,
        unpress: bool,
    ) {
        {
            let mut state = sync.borrow_mut();
            state.escape_listener = None;
            state.last_placement_active = false;
            state.last_edit_mode = None;
        }
        if let Some(placement) = placement {
            placement.clear_silent();
        }
        if unpress {
            edit_mode.set(None);
        }
    }

    fn arm_escape(
        &mut self,
        placement: PlacementDraftController,
        transient: Signal<TransientView>,
        bridge: Option<Viewport3dControlBridge>,
        edit_mode: Signal<Option<usize>>,
    ) {
        self.escape_listener = on_escape_key(move || {
            placement.cancel(Some(transient), bridge.as_ref(), Some(edit_mode));
        });
    }
}

pub(crate) fn use_placement_mode_sync(
    scope: &Scope,
    transient_signal: Signal<TransientView>,
    snapshot_meta: Option<SnapshotMeta>,
) -> (Signal<Option<usize>>, EventHandler<KeyboardEvent>) {
    let runtime = use_context::<Rc<Runtime>>();
    let placement = use_context::<PlacementDraftController>();
    let bridge = try_use_context::<Viewport3dControlBridge>();
    let fallback_edit_mode = use_signal(|| None::<usize>);
    let mut edit_mode = try_use_context::<crate::workspace::CaseWorkspaceState>()
        .map_or(fallback_edit_mode, |state| state.edit_mode());
    let sync_state = use_hook(|| Rc::new(RefCell::new(PlacementSyncState::default())));
    // Moving or rotating a cell on a sloped floor changes its top even when
    // selection stays put. Track only that height and selection, never camera revisions.
    use_effect(use_reactive(
        (
            &placement.selected_id(),
            &placement
                .with_target(PlacementDraftSession::active_layer_z_mm)
                .flatten(),
        ),
        move |_| placement.sync_placement_view(Some(transient_signal)),
    ));
    use_effect(use_reactive(
        (
            scope,
            &edit_mode(),
            &placement.is_active(),
            &placement.is_active_for(scope),
            &snapshot_meta,
        ),
        {
            let bridge = bridge.clone();
            let sync_state = sync_state.clone();
            move |(scope, edit_val, placement_active, scope_matches, _meta)| {
                let mut state = sync_state.borrow_mut();
                let scope_switched = state.last_scope.as_ref().is_some_and(|prev| *prev != scope);
                if scope_switched || state.last_scope.is_none() {
                    state.last_scope = Some(scope.clone());
                }
                if placement_active && (scope_switched || !scope_matches) {
                    drop(state);
                    PlacementSyncState::clear_and_unpress(
                        &sync_state,
                        Some(placement),
                        edit_mode,
                        matches!(edit_val, Some(0..=2)),
                    );
                    return;
                }

                let prev_edit = state.last_edit_mode;
                let prev_active = state.last_placement_active;
                state.last_edit_mode = edit_val;
                state.last_placement_active = placement_active;

                // Direct controller entry syncs edit_mode cleanly without fighting toggles.
                if placement_active && !prev_active {
                    let group = placement.with_session(|s| s.entry_edit_group).unwrap_or(1);
                    if !matches!(edit_val, Some(0..=2)) {
                        state.last_edit_mode = Some(group);
                        drop(state);
                        edit_mode.set(Some(group));
                    } else {
                        drop(state);
                    }
                    sync_state.borrow_mut().arm_escape(
                        placement,
                        transient_signal,
                        bridge.clone(),
                        edit_mode,
                    );
                    return;
                }

                // Direct controller cancel/apply clears Escape listener.
                if !placement_active && prev_active {
                    state.escape_listener = None;
                    if matches!(edit_val, Some(0..=2)) {
                        drop(state);
                        PlacementSyncState::clear_and_unpress(&sync_state, None, edit_mode, true);
                        return;
                    }
                }

                if placement_active
                    && prev_edit != edit_val
                    && let Some(group @ 0..=2) = edit_val
                {
                    placement.switch_edit_group(group, Some(transient_signal));
                }

                // Capture the user's pose before changing to the top view.
                if matches!(edit_val, Some(0..=2))
                    && prev_edit != edit_val
                    && !placement_active
                    && let Some(group) = edit_val
                {
                    drop(state);
                    if placement
                        .enter(
                            &runtime,
                            &scope,
                            group,
                            Some(transient_signal),
                            bridge.as_ref(),
                            // Capture the live transient view + camera pose at
                            // entry, not from an earlier render.
                            None,
                        )
                        .is_ok()
                    {
                        if let Some(bridge) = &bridge {
                            let _ = bridge.view(crate::shared_viewer::CameraViewPreset::Top);
                        }
                        let mut sync_ref = sync_state.borrow_mut();
                        sync_ref.last_placement_active = true;
                        sync_ref.arm_escape(placement, transient_signal, bridge.clone(), edit_mode);
                    } else {
                        PlacementSyncState::clear_and_unpress(&sync_state, None, edit_mode, true);
                    }
                    return;
                }

                // Toolbar toggle off exits placement draft mode and restores camera/visibility.
                if edit_val.is_none() && matches!(prev_edit, Some(0..=2)) && placement_active {
                    state.escape_listener = None;
                    state.last_placement_active = false;
                    drop(state);
                    placement.cancel(Some(transient_signal), bridge.as_ref(), None);
                    return;
                }

                // Active placement session tracks external revision / construction changes.
                if placement_active {
                    drop(state);
                    if let Some(accepted) = runtime.with_model(|model| model.accepted.clone()) {
                        let _ = placement.check_freshness(&accepted, &scope);
                    }
                }
            }
        },
    ));
    // Clear any router-owned placement draft when Case unmounts so stale drafts
    // never survive teardown into another workspace or scope.
    use_drop({
        let sync_state = sync_state.clone();
        move || {
            sync_state.borrow_mut().escape_listener = None;
            placement.clear_silent();
        }
    });
    let onkeydown = use_callback(move |event: KeyboardEvent| {
        if !placement.is_active() {
            return;
        }
        if placement.handle_keydown(
            &event.key().to_string(),
            event.modifiers().shift(),
            Some(transient_signal),
            bridge.as_ref(),
            Some(edit_mode),
        ) {
            event.prevent_default();
            event.stop_propagation();
        }
    });
    (edit_mode, onkeydown)
}

struct PlacementLiveOverlay {
    session: Option<PlacementDraftSession>,
    handles: Vec<ViewerHandle>,
    live_frame: Option<Rc<LivePreviewBuffers>>,
    callout: Option<LiveCallout>,
    companion: Option<CompanionHalfSource>,
    selected_ids: Vec<String>,
}

fn live_frame_for_session(
    cache: &RefCell<PlacementLiveCache>,
    session: &PlacementDraftSession,
    selected: Option<&str>,
    height_map: Option<&crate::battery_height_map_overlay::BatteryHeightMapOverlayState>,
) -> (Option<Rc<LivePreviewBuffers>>, Option<LiveCallout>) {
    let mut cache = cache.borrow_mut();
    let (mut buffers, callout) = build_placement_live_frame(
        &mut cache,
        &session.evaluations,
        session.mirror_transform,
        &session.part_references,
        selected,
    );
    let fit_callout = cache.add_battery_preview(session, selected, height_map, &mut buffers);
    let battery_id =
        boardstudio_core_mechanical::mechanical::live_interference::placement_draft::BATTERY_ITEM_ID;
    let callout = if selected == Some(battery_id) {
        fit_callout.or_else(|| {
            session.evaluation_for(battery_id).and_then(|eval| {
                crate::case_live_preview::placement_worst_callout(
                    std::slice::from_ref(eval),
                    Some(battery_id),
                    &session.part_references,
                )
            })
        })
    } else {
        callout.or(fit_callout)
    };
    (Some(Rc::new(buffers)), callout)
}

fn use_placement_live_overlay(
    scope: &Scope,
    live_preview: bool,
    exact_scene: Option<&Rc<CadScene>>,
    displayed_scene: Option<&Rc<CadScene>>,
    mechanical_settings: Option<&MechanicalSettingsState>,
) -> PlacementLiveOverlay {
    let runtime = use_context::<Rc<Runtime>>();
    let placement = use_context::<PlacementDraftController>();
    let session = placement
        .with_session(|session| (session.scope == *scope).then(|| session.clone()))
        .flatten();
    let height_map = placement.height_map_state();
    // Key excludes `battery.at`, so pointer drags never restart or write height_map.
    let height_map_sync_key = session
        .as_ref()
        .filter(|s| height_map.enabled && s.stale.is_none())
        .and_then(PlacementDraftSession::battery_height_map_key);
    use_effect(use_reactive(
        (&height_map.enabled, &height_map_sync_key),
        move |_| placement.sync_battery_height_map(),
    ));
    let placement_live_cache = use_hook(|| Rc::new(RefCell::new(PlacementLiveCache::default())));
    let companion_half = session.as_ref().and_then(|session| {
        let identity = session.companion_identity.as_ref()?;
        let companion_scope = Scope {
            session_epoch: session.scope.session_epoch,
            scope_epoch: session.scope.scope_epoch,
            document_id: session.scope.document_id.clone(),
            board_id: identity.board_id.clone(),
            instance_id: Some(identity.half_id.clone()),
        };
        Some((identity.clone(), companion_scope))
    });
    let companion_scene = use_companion_scene(&runtime, companion_half.as_ref().map(|(_, s)| s));
    let (handles, live_frame, callout, companion, selected_ids) = if let Some(session) =
        session.as_ref()
    {
        let handles = exact_scene
            .or(displayed_scene)
            .map_or_else(Vec::new, |scene| {
                crate::case_handles::project_placement_handles(
                    scene,
                    &session.draft,
                    &session.evaluations,
                    &session.config,
                )
            });
        let (live_frame, callout) = live_frame_for_session(
            &placement_live_cache,
            session,
            session.selected_id.as_deref(),
            Some(&height_map),
        );
        // A half without a scene cannot project, so it joins once meshed.
        let companion = companion_half
            .zip(companion_scene)
            .map(|((identity, scope), scene)| CompanionHalfSource {
                identity,
                scope,
                scene: Some(scene),
                preview: None,
                model_rows: None,
                keycaps_preview: None,
            });
        let selected = session
            .selected_id
            .as_deref()
            .and_then(|id| session.evaluation_for(id))
            .and_then(|eval| Some(placement_proxy_ids(&eval.item_id, eval.geometry.as_ref()?)))
            .unwrap_or_default();
        (handles, live_frame, callout, companion, selected)
    } else {
        let handles = exact_scene.map_or_else(Vec::new, |scene| {
            let settings = mechanical_settings
                .filter(|settings| settings.is_editable_for(&scene.scope, &scene.snapshot));
            crate::case_handles::project_handles(
                scene,
                settings.is_some(),
                settings.and_then(MechanicalSettingsState::configuration),
            )
        });
        // Outside placement mode only a handle drag in flight has proxies.
        let instant = placement
            .with_instant(|session| {
                (live_preview && session.scope == *scope).then(|| {
                    live_frame_for_session(
                        &placement_live_cache,
                        session,
                        session.focus_ids.first().map(String::as_str),
                        None,
                    )
                })
            })
            .flatten();
        match instant {
            Some((live_frame, callout)) => (handles, live_frame, callout, None, Vec::new()),
            None => {
                placement_live_cache.borrow_mut().clear();
                (handles, None, None, None, Vec::new())
            }
        }
    };
    PlacementLiveOverlay {
        session,
        handles,
        live_frame,
        callout,
        companion,
        selected_ids,
    }
}

// Live render snapshot for the stable signal callbacks below. Refreshed
// every render; `on_signal`/`on_display_change` read it through
// `use_callback` so the prop identities never churn while always seeing
// the latest scene, settings and preview toggle (zero `Callback::new` in
// render bodies).
#[derive(Default)]
struct SignalLive {
    displayed_scene: Option<Rc<CadScene>>,
    exact_scene: Option<Rc<CadScene>>,
    preview: Option<Rc<NativePreviewSnapshot>>,
    handles: Vec<ViewerHandle>,
    settings: Option<MechanicalSettingsState>,
    live_preview: bool,
    is_parametric_overlay: bool,
}

impl SignalLive {
    fn is_current(
        &self,
        runtime: &Runtime,
        instance_selection: InstanceSelection,
        identity: &ViewerIdentity,
    ) -> bool {
        match self.displayed_scene.as_ref() {
            Some(scene) => {
                // Read-only projection without cloning the whole `ReadModel`.
                let (accepted_current, inst_current) = runtime.with_model(|model| {
                    let owner = ScopedOwner::new(
                        identity.scope.clone(),
                        identity.snapshot_token,
                        identity.revision,
                    );
                    let accepted_current =
                        owner.is_current(Some(&scene.scope), Some(&scene.snapshot), None)
                            && owner.is_current(
                                runtime.scope().as_ref(),
                                model.accepted.as_ref(),
                                None,
                            );
                    (accepted_current, instance_selection.is_current(model))
                });
                if !(accepted_current && inst_current) {
                    return false;
                }
                // An active parametric overlay rides on a warm Exact scene
                // with the same token; accepted currency above already
                // guards staleness, so viewer events stay accepted.
                if self.is_parametric_overlay && !scene.is_exact() {
                    return true;
                }
                let retained = runtime.cad_scene();
                if scene.is_exact() {
                    retained.is_some_and(|current| Rc::ptr_eq(&current, scene))
                } else {
                    retained
                        .is_none_or(|current| !current.is_exact() || current.token != scene.token)
                }
            }
            None => self.preview.as_ref().is_some_and(|preview| {
                identity.scope.same_location(&preview.owner.scope)
                    && identity.snapshot_token == preview.owner.snapshot_token
                    && runtime.native_case_preview().is_some_and(|current| {
                        current.owner == preview.owner && Rc::ptr_eq(&current.lease, &preview.lease)
                    })
            }),
        }
    }
}

fn use_stage_signal_callbacks(
    transient: Signal<TransientView>,
    snapshot: SignalLive,
    placement_session: Option<&PlacementDraftSession>,
) -> (
    EventHandler<ScopedViewerSignal>,
    EventHandler<ScopedDisplayChange>,
    Option<Vec<ViewerHandle>>,
    Option<String>,
) {
    let runtime = use_context::<Rc<Runtime>>();
    let selection = use_context::<CaseSelection>();
    let placement = use_context::<PlacementDraftController>();
    let instance_selection = use_context::<InstanceSelection>();
    let selection_adapter = use_context::<SelectionAdapter>();
    let bridge = try_use_context::<Viewport3dControlBridge>();
    let gesture = use_hook(|| Rc::new(RefCell::new(CaseDrag::default())));
    let mut handle_preview = use_signal(|| None::<Vec<ViewerHandle>>);
    let mut gesture_message = use_signal(|| None::<String>);
    let has_exact_scene = snapshot.exact_scene.is_some();
    let drag_key = snapshot.exact_scene.as_ref().map(Rc::as_ptr);
    let last_drag_key = use_hook(|| Rc::new(Cell::new(drag_key)));
    use_effect(use_reactive(&drag_key, {
        let gesture = gesture.clone();
        let bridge = bridge.clone();
        move |next_key| {
            if last_drag_key.replace(next_key) != next_key {
                retire_drag(&gesture, placement, Some(transient), bridge.as_ref());
                handle_preview.set(None);
                gesture_message.set(None);
            }
        }
    }));
    use_drop({
        let gesture = gesture.clone();
        let bridge = bridge.clone();
        move || {
            retire_drag(&gesture, placement, Some(transient), bridge.as_ref());
        }
    });
    let live = use_hook(|| Rc::new(RefCell::new(SignalLive::default())));
    *live.borrow_mut() = snapshot;
    let on_signal = use_callback({
        let signal_live = live.clone();
        let target = selection.target;
        let runtime = runtime.clone();
        move |event: ScopedViewerSignal| {
            let live_ref = signal_live.borrow();
            if !event.is_current()
                || !live_ref.is_current(&runtime, instance_selection, &event.identity)
            {
                return;
            }
            let is_pick = matches!(event.kind, ViewerSignalKind::Picked(_));
            match event.kind {
                ViewerSignalKind::Failed(message) => runtime.report(message),
                ViewerSignalKind::Picked(id) | ViewerSignalKind::LayerSelected(id) => {
                    if is_pick
                        && let Some(preview) = live_ref.preview.as_ref()
                        && select_native_preview_model(
                            &runtime,
                            instance_selection,
                            &selection_adapter,
                            preview,
                            &event.identity,
                            &id,
                        )
                    {
                        return;
                    }
                    let Some(scene) = live_ref.displayed_scene.as_ref() else {
                        return;
                    };
                    let support_id = placement
                        .is_active_for(&scene.scope)
                        .then(|| picked_gasket_support_id(&id))
                        .flatten();
                    if is_layer(scene, &id) {
                        target.select_layer(scene.scope.clone(), id.clone());
                        if let Some(support_id) = support_id {
                            placement.select_item(Some(support_id.to_owned()));
                        }
                    } else if let Some(support_id) = support_id
                        && placement.candidate(support_id).is_some_and(|candidate| {
                            matches!(candidate.item, PlacementItem::GasketSupport { .. })
                        })
                    {
                        placement.select_item(Some(support_id.to_owned()));
                        target.select_layer(
                            scene.scope.clone(),
                            mechanical_settings::gasket_lower_layer(support_id),
                        );
                    }
                }
                ViewerSignalKind::HandleGesture {
                    phase,
                    handle_id,
                    point,
                } => {
                    if let Some(scene) = live_ref.exact_scene.as_ref() {
                        handle_case_gesture(
                            CaseGestureContext {
                                scene,
                                identity: &event.identity,
                                settings: live_ref.settings.as_ref(),
                                handles: &live_ref.handles,
                                gesture: &gesture,
                                preview: handle_preview,
                                message: gesture_message,
                                selection: target,
                                runtime: &runtime,
                                live_preview: live_ref.live_preview,
                                placement,
                                transient: Some(transient),
                                bridge: bridge.as_ref(),
                            },
                            phase,
                            &handle_id,
                            point,
                        );
                    }
                }
                _ => {}
            }
        }
    });
    let on_display_change = use_callback(move |event: ScopedDisplayChange| {
        let live_ref = live.borrow();
        if event.is_current() && live_ref.is_current(&runtime, instance_selection, &event.identity)
        {
            selection.save_display(&event.identity.scope, event.display);
        }
    });
    let handle_preview = has_exact_scene.then(|| handle_preview.cloned()).flatten();
    let gesture_message = resolve_placement_priority_message(placement_session, placement.error())
        .or_else(|| gesture_message.cloned());
    (
        on_signal,
        on_display_change,
        handle_preview,
        gesture_message,
    )
}

fn viewport_handles(
    handles: &[ViewerHandle],
) -> Vec<boardstudio_web_ui_shared::viewport_3d::ViewportHandle> {
    handles
        .iter()
        .map(crate::case_handles::viewport_handle)
        .collect()
}

/// Canvas-scope Case stage: owns every signal written at 60 Hz during a
/// handle drag (`handle_preview`, `gesture_message`, `edit_mode`, and the
/// placement drafts it reads) plus the gesture dispatch
/// itself, so Move frames re-render only this leaf — never the `CaseViewport`
/// shell (keycap fit, `runtime.model()` reads and selection summaries stay
/// put until low-frequency state actually changes).
#[component]
fn CaseViewportStage(
    source: CaseViewportSource,
    keycaps_preview: Option<Rc<crate::runtime::KeycapsCadPreview>>,
    model_rows: Option<crate::model_delivery::ModelDeliveryRows>,
    selected_layer: String,
    display: CaseDisplay,
    selected_reference: Option<String>,
) -> Element {
    let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:case_viewport_build");
    #[cfg(test)]
    STAGE_BUILDS.with(|count| count.set(count.get() + 1));
    let store = use_app_store();
    let settings_slot = try_use_context::<mechanical_settings::MechanicalSettingsSlot>();
    let case_transient =
        try_use_context::<crate::cad_presentation::CaseTransientView>().map(|slot| slot.0);
    let local_transient = use_signal(TransientView::default);
    let transient_signal = case_transient.unwrap_or(local_transient);
    let hide_inline_toolbar = case_transient.is_some();
    let automatic = use_context::<crate::CaseGenerationState>().automatic;
    let live_preview = use_memo(move || automatic.read().enabled())();
    let CaseViewportSource {
        scope,
        displayed_scene,
        exact_scene,
        preview,
    } = source;
    let snapshot_meta = (store.snapshot_meta)();
    let overlay_scene = use_parametric_overlay(
        &scope,
        exact_scene.as_ref(),
        snapshot_meta.as_ref().map(|meta| meta.revision),
    );
    let is_parametric_overlay = overlay_scene.is_some();
    let displayed_scene = overlay_scene.or(displayed_scene);
    let mechanical_settings = exact_scene
        .as_ref()
        .and_then(|_| settings_slot.map(|slot| slot.current()));
    let selection = use_context::<CaseSelection>();
    let theme = use_context::<ResolvedAppearance>().0;
    let (edit_mode, onkeydown) = use_placement_mode_sync(&scope, transient_signal, snapshot_meta);
    let focus_request = exact_scene.as_ref().and_then(|scene| {
        let id = selection
            .target
            .layer
            .read()
            .as_ref()
            .filter(|selected| {
                selected.focus == Some((scene.token, scene.snapshot.document.revision))
                    && selected.scope == scene.scope
                    && is_layer(scene, &selected.id)
            })
            .map(|selected| selected.id.clone())?;
        Some(ViewerFocusRequest {
            scope: scene.scope.clone(),
            snapshot_token: scene.token,
            revision: scene.snapshot.document.revision,
            navigation_id: 0,
            target_ids: vec![id],
        })
    });
    let live_overlay = use_placement_live_overlay(
        &scope,
        live_preview,
        exact_scene.as_ref(),
        displayed_scene.as_ref(),
        mechanical_settings.as_ref(),
    );
    let handles = viewport_handles(&live_overlay.handles);
    let (on_signal, on_display_change, handle_preview, gesture_message) =
        use_stage_signal_callbacks(
            transient_signal,
            SignalLive {
                displayed_scene: displayed_scene.clone(),
                exact_scene: exact_scene.clone(),
                preview: preview.clone(),
                handles: live_overlay.handles,
                settings: mechanical_settings,
                live_preview,
                is_parametric_overlay,
            },
            live_overlay.session.as_ref(),
        );
    // Case is 3D-only: the viewport always fills the 3D stage layer while
    // keycap feedback and collision findings stay non-overlapping siblings
    // below it inside `section[aria-label="Case assembly"]`.
    let stage = boardstudio_web_ui_shared::canvas_surface::stage_layer_attrs(
        boardstudio_web_ui_shared::canvas_surface::StageMode::Mode3D,
    );
    let mut displayed_callout = use_signal(|| None::<LiveCallout>);
    if *displayed_callout.peek() != live_overlay.callout {
        displayed_callout.set(live_overlay.callout);
    }
    rsx! {
        div {
            id: "{stage.id}",
            class: "{stage.class}",
            "data-stage-mode": "{stage.data_stage_mode}",
            tabindex: live_overlay.session.is_some().then_some("0"),
            onkeydown,
            Viewport3D {
                source: ViewportSource::Case(CaseViewerSource {
                    scene: displayed_scene,
                    is_parametric_overlay,
                    preview,
                    toolbar_extra: None,
                    edit_labels: vec![],
                    edit_mode: Some(edit_mode),
                    exact_scene,
                    handles,
                    handle_preview: handle_preview.as_deref().map(viewport_handles),
                    gesture_message,
                    selected_reference,
                }),
                keycaps_preview,
                model_rows: model_rows.clone(),
                selected_layer,
                selected_ids: live_overlay.selected_ids,
                live_preview: live_overlay.live_frame,
                display,
                resolved_theme: theme,
                on_signal,
                on_display_change,
                focus_request,
                external_transient: Some(transient_signal),
                hide_inline_toolbar,
                companion: live_overlay.companion,
                overlay: Some(rsx! {
                    CaseLiveCalloutOverlay { callout: displayed_callout }
                }),
            }
        }
    }
}

type CompanionKey = (Scope, SnapshotToken, u64);

/// The split board's other half as a Tier 1 scene, meshed by the mechanical
/// worker so the page never resolves it. The last scene for this half stays up
/// while the next revision is meshed.
fn use_companion_scene(runtime: &Rc<Runtime>, scope: Option<&Scope>) -> Option<Rc<CadScene>> {
    let key: Option<CompanionKey> = scope
        .zip(runtime.with_model(|model| model.accepted.clone()))
        .map(|(scope, accepted)| (scope.clone(), accepted.token, accepted.document.revision));
    let cache = use_hook(|| Rc::new(RefCell::new(None::<(CompanionKey, Rc<CadScene>)>)));
    let mut arrived = use_signal(|| 0_u64);
    let _ = arrived();
    let mut cached = cache.borrow_mut();
    if let Some(key) = &key
        && cached.as_ref().is_none_or(|(held, _)| held != key)
        && let Some(scene) = runtime.case_fast_preview(&key.0)
    {
        *cached = Some((key.clone(), scene));
    }
    let pending = key.filter(|key| cached.as_ref().is_none_or(|(held, _)| held != key));
    let task = use_hook(|| Rc::new(Cell::new(None::<dioxus::core::Task>)));
    use_drop({
        let task = task.clone();
        move || {
            if let Some(task) = task.take() {
                task.cancel();
            }
        }
    });
    let runtime = runtime.clone();
    use_effect(use_reactive((&pending,), move |(pending,)| {
        if let Some(task) = task.take() {
            task.cancel();
        }
        let Some((scope, token, revision)) = pending else {
            return;
        };
        let Some(accepted) = runtime
            .with_model(|model| model.accepted.clone())
            .filter(|accepted| accepted.token == token && accepted.document.revision == revision)
        else {
            return;
        };
        let runtime = runtime.clone();
        task.set(Some(spawn(async move {
            runtime
                .request_companion_fast_preview(accepted, scope)
                .await;
            arrived += 1;
        })));
    }));
    cached
        .as_ref()
        .filter(|(held, _)| scope.is_some_and(|scope| scope.same_location(&held.0)))
        .map(|(_, scene)| scene.clone())
}

/// Case viewport shell: resolves accepted scenes, keycap fit and selection
/// summaries (low-frequency state) and hosts [`CaseViewportStage`], which
/// owns every signal written at 60 Hz during a handle drag.
#[component]
pub(crate) fn CaseViewport(
    source: CaseViewportSource,
    model_rows: Option<crate::model_delivery::ModelDeliveryRows>,
) -> Element {
    let fallback_placement = use_placement_draft_controller();
    let placement = try_use_context::<PlacementDraftController>().unwrap_or(fallback_placement);
    use_context_provider(|| placement);
    let runtime = use_context::<Rc<Runtime>>();
    // Current and retained completed scenes can both anchor the keycap fit.
    let keycaps_scene = source
        .displayed_scene
        .clone()
        .filter(|scene| scene.is_exact());
    let keycaps_enabled = source.displayed_scene.is_some() || source.preview.is_some();
    let (keycaps_preview, keycaps_feedback) = use_case_keycaps(
        runtime.clone(),
        &source.scope,
        keycaps_scene,
        keycaps_enabled,
    );
    let selection_adapter = use_context::<SelectionAdapter>();
    let selection = use_context::<CaseSelection>();
    let store = use_app_store();
    let selected_reference = use_memo(use_reactive((&source.scope,), {
        let runtime = runtime.clone();
        move |(scope,)| {
            let context = selection_adapter.selected_context.read();
            let selected = context
                .as_ref()
                .filter(|selected| selected.scope == scope)?;
            drop(store.selection.read());
            let _ = (store.snapshot_meta)();
            runtime.with_model(|model| {
                crate::case_selection::selected_part_summary(model, Some(selected))
                    .map(|summary| summary.title)
            })
        }
    }))();
    let display = use_memo(use_reactive((&source.scope,), move |(scope,)| {
        selection.display_value(&scope)
    }))();
    let selected_layer = source.displayed_scene.as_ref().map_or_else(
        || "pcb".to_owned(),
        |scene| {
            let layer = selection.target.layer_id(&source.scope);
            if is_layer(scene, &layer) {
                layer
            } else {
                String::new()
            }
        },
    );
    rsx! {
        CaseViewportStage {
            source,
            keycaps_preview,
            model_rows,
            selected_layer,
            display,
            selected_reference,
        }
        {keycaps_feedback}
    }
}

/// Projected worst-hit callout: one terse HTML label anchored
/// at the interference marker through the main-stage bridge. Reads the
/// camera revision here — never at the workspace root — so orbiting during
/// a drag only re-renders this leaf. Hidden whenever the anchor projects
/// off-screen or behind the camera, and absent without a stage bridge.
#[component]
fn CaseLiveCalloutOverlay(callout: Signal<Option<LiveCallout>>) -> Element {
    let Some(bridge) = try_use_context::<crate::shared_viewer::Viewport3dControlBridge>() else {
        return rsx! {};
    };
    let Some(callout) = callout() else {
        return rsx! {};
    };
    // Only subscribe to the per-camera-frame revision when a callout is
    // actually visible; otherwise orbit/pan frames re-render nothing.
    let _camera_revision = bridge.camera_revision();
    if !bridge.is_active() {
        return rsx! {};
    }
    let projected =
        bridge.project_points(&[[callout.at.x as f32, callout.at.y as f32, callout.z as f32]]);
    let Some(point) = projected.into_iter().next().filter(|point| point.visible) else {
        return rsx! {};
    };
    let (severity, severity_class) = if callout.red {
        ("red", "border-destructive text-destructive")
    } else {
        ("amber", "border-warning text-warning")
    };
    rsx! {
        div {
            class: "pointer-events-none absolute z-[4] -translate-x-1/2 -translate-y-full rounded-sm border bg-card px-2 py-1 font-mono text-xs whitespace-nowrap {severity_class}",
            style: "left:{point.x}px; top:{point.y}px",
            "data-case-live-callout": "true",
            "data-severity": severity,
            "aria-hidden": "true",
            "{callout.text}"
        }
    }
}

fn select_native_preview_model(
    runtime: &Rc<Runtime>,
    instance_selection: InstanceSelection,
    adapter: &SelectionAdapter,
    preview: &Rc<crate::case_preview::NativePreviewSnapshot>,
    identity: &ViewerIdentity,
    model_reference: &str,
) -> bool {
    let owner = &preview.owner;
    // Read-only projection: instance currency plus the owned part context,
    // without cloning the whole `ReadModel`.
    let part_context = runtime.with_model(|model| {
        if !instance_selection.is_current(model)
            || runtime.native_case_preview().is_none_or(|current| {
                current.owner != *owner || !Rc::ptr_eq(&current.lease, &preview.lease)
            })
        {
            return None;
        }
        let part_id = crate::case_preview::native_preview_pick_part_id(
            preview,
            &identity.scope,
            model_reference,
        )?;
        boardstudio_web_ui_model::tree::context_for_part(model, &part_id)
    });
    let Some(context) = part_context else {
        return false;
    };
    crate::selection::submit_context(
        runtime,
        adapter,
        crate::selection::ContextRequest {
            scope: identity.scope.clone(),
            context,
            mode: boardstudio_application::SelectionMode::Replace,
        },
    );
    true
}

fn picked_gasket_support_id(id: &str) -> Option<&str> {
    mechanical_settings::gasket_support_id(id)
        .or_else(|| {
            id.strip_prefix("live-proxy:gasket:").map(|rest| {
                rest.strip_suffix(":upper")
                    .or_else(|| rest.strip_suffix(":stem"))
                    .unwrap_or(rest)
            })
        })
        .or_else(|| {
            let (support_id, side) = id.strip_prefix("gasket:")?.rsplit_once(':')?;
            matches!(side, "tadpole" | "tadpole-stem" | "tadpole-upper").then_some(support_id)
        })
}

fn is_layer(scene: &CadScene, id: &str) -> bool {
    id == "pcb"
        || scene.result.bodies.iter().any(|body| body.id == id)
        || scene.mechanical.as_ref().is_some_and(|assembly| {
            let supports = &assembly.gasket_supports;
            assembly.stack.iter().any(|layer| layer.id == id)
                || is_gasket_layer(id, supports, |support| &support.id)
        })
}

#[cfg(test)]
mod tests;
