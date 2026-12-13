//! Case scene admission, selection, display preferences, and edit gestures.

mod gesture;
mod placement_draft;
mod placement_session;
mod selection;
use gesture::{CaseDrag, CaseGestureContext, handle_case_gesture, retire_drag};
pub(crate) use placement_draft::{
    PlacementDraftController, PlacementDraftSession, use_placement_draft_controller,
};
pub use selection::{CaseSelection, LayerSelection};

use crate::case_live_preview::{
    LiveCallout, PlacementLiveCache, build_placement_live_frame, placement_proxy_ids,
};

use crate::case_preview::NativePreviewSnapshot;
use crate::mechanical_settings::{
    self, MechanicalSettingsPatchExt, MechanicalSettingsState, is_gasket_layer,
};
use crate::parametric_preview::CaseParametricPreviewController;
use crate::runtime::{CadScene, Runtime};
use crate::shared_viewer::{
    CaseDisplay, CaseViewerSource, CompanionHalfSource, ScopedDisplayChange, ScopedViewerSignal,
    TransientView, ViewerFocusRequest, ViewerHandle, ViewerIdentity, ViewerSignalKind, Viewport3D,
    Viewport3dControlBridge, ViewportSource,
};
use crate::{InstanceSelection, ResolvedAppearance, selection::SelectionAdapter};
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_core_mechanical::mechanical::change::{GasketSupportChange, PairChange};
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementItem;
use boardstudio_model::model::MechanicalAssembly;
use boardstudio_web_ui_model::{ScopedOwner, store::PtrRc, use_app_store};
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
    content_fingerprint: [u8; 32],
    // Only exact prepared bodies enter the fit resolver. Their content is
    // comparable across accepted revisions.
    exact: Option<Rc<crate::runtime::CadScene>>,
}

impl PartialEq for CaseKeycapsSource {
    fn eq(&self, other: &Self) -> bool {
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
    let fingerprint = use_memo(use_reactive((&snapshot_meta, scope, &enabled), {
        let runtime = runtime.clone();
        move |(_, scope, enabled)| {
            if !enabled {
                return None;
            }
            let accepted = runtime.with_model(|model| model.accepted.clone())?;
            runtime.cached_keycaps_input_fingerprint(&accepted, &scope)
        }
    }))();
    let current = enabled
        .then(|| {
            runtime
                .with_model(|model| model.accepted.clone())
                .filter(|accepted| {
                    snapshot_meta.is_some_and(|meta| {
                        ScopedOwner::new(scope.clone(), meta.token, meta.revision).is_current(
                            runtime.scope().as_ref(),
                            Some(accepted),
                            None,
                        )
                    })
                })
        })
        .flatten();
    let source = fingerprint
        .zip(current.as_ref())
        .map(|(content_fingerprint, _)| CaseKeycapsSource {
            scope: scope.clone(),
            content_fingerprint,
            exact,
        });
    let mut retry = use_signal(|| 0_u64);
    let resolved = use_memo(use_reactive((&source, &retry()), {
        let runtime = runtime.clone();
        move |(source, _retry)| {
            source.map(|source| {
                let accepted = runtime
                    .with_model(|model| model.accepted.clone())
                    .ok_or("No accepted Keycaps source")?;
                runtime.resolve_case_keycaps_preview(
                    source.scope,
                    accepted.token,
                    accepted.document.revision,
                )
            })
        }
    }));
    let resolved = resolved.read();
    let (input, resolve_error) = match resolved.as_ref() {
        Some(Ok(fit)) => {
            let blocked = fit.specs.is_empty()
                || fit
                    .findings
                    .iter()
                    .any(|finding| finding.severity == boardstudio_model::model::Severity::Error);
            let input = if blocked {
                None
            } else {
                current
                    .as_ref()
                    .map(|accepted| crate::runtime::KeycapsPreviewInput {
                        scope: scope.clone(),
                        token: accepted.token,
                        revision: accepted.document.revision,
                        specs: fit.specs.clone(),
                    })
            };
            (input, None)
        }
        Some(Err(error)) => (None, Some(error.clone())),
        None => (None, None),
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
    let runtime = use_context::<Rc<Runtime>>();
    let store = use_app_store();
    let settings_slot = try_use_context::<mechanical_settings::MechanicalSettingsSlot>();
    let placement = use_context::<PlacementDraftController>();
    let preview_ctl = try_use_context::<CaseParametricPreviewController>();
    let bridge = try_use_context::<Viewport3dControlBridge>();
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
    // Parametric slider overlay: the retained preview frame feeds projection
    // as a FastPreview scene (unkeyed, so the warm pool and its projection
    // cache stay clean) while roles, explosion groups, and layer labels ride
    // the shared prepared IR. A landed exact scene for the overlay token
    // supersedes it, so the settled scene swaps in with zero flash.
    let retained_preview = preview_ctl.and_then(|controller| controller.preview_scene());
    let scrub_active = preview_ctl.is_some_and(|controller| controller.scrub_active());
    let overlay_scene = retained_preview.as_ref().and_then(|retained| {
        let superseded = is_overlay_superseded(exact_scene.as_ref(), &retained.scene, scrub_active);
        (!superseded).then(|| retained.scene.clone())
    });
    let is_parametric_overlay = overlay_scene.is_some();
    let displayed_scene = overlay_scene.or(displayed_scene);
    let mechanical_settings = exact_scene
        .as_ref()
        .and_then(|_| settings_slot.map(|slot| slot.current()));
    let instance_selection = use_context::<InstanceSelection>();
    let selection_adapter = use_context::<SelectionAdapter>();
    let selection = use_context::<CaseSelection>();
    let theme = use_context::<ResolvedAppearance>().0;
    let fallback_edit_mode = use_signal(|| None::<usize>);
    let mut edit_mode = try_use_context::<crate::workspace::CaseWorkspaceState>()
        .map_or(fallback_edit_mode, |state| state.edit_mode());

    // Load bundled mounting-hole template asynchronously after paint so single-commit
    // placement Apply attaches the template cleanly.
    let mut hole_loading = use_signal(|| false);
    let mut hole_loaded = use_signal(|| false);
    use_effect(move || {
        if *hole_loading.peek() || *hole_loaded.peek() {
            return;
        }
        hole_loading.set(true);
        spawn(async move {
            #[cfg(target_arch = "wasm32")]
            boardstudio_web_runtime::platform::yield_for_paint().await;
            if let Ok(definition) = crate::parts::load_mounting_hole_definition().await {
                placement.set_mounting_hole(Some(definition));
                hole_loaded.set(true);
            }
            hole_loading.set(false);
        });
    });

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
    let sync_state = use_hook(|| Rc::new(RefCell::new(PlacementSyncState::default())));
    let snapshot_meta = (store.snapshot_meta)();
    let current_edit_mode = edit_mode();
    let placement_active_now = placement.is_active();
    let placement_scope_matches = placement.is_active_for(&scope);
    // Parametric preview sync: scope moves cancel the scrub; an accepted
    // revision past the retained base re-keys the overlay (the commit path
    // already re-keys synchronously — this covers external advances); the
    // settled exact scene for the overlay token clears it with zero flash.
    // A failed commit already reverted in `committed`, so a lingering
    // retained-but-superseded frame can only be a settled truth.
    let overlay_token = retained_preview
        .as_ref()
        .map(|retained| retained.scene.token);
    let overlay_base = retained_preview
        .as_ref()
        .map(|retained| retained.base_revision);
    let accepted_revision = snapshot_meta.as_ref().map(|meta| meta.revision);
    let settled_token = exact_scene.as_ref().map(|scene| scene.token);
    use_effect(use_reactive(
        (
            &scope,
            &accepted_revision,
            &settled_token,
            &overlay_token,
            &overlay_base,
        ),
        move |(scope, accepted, settled, overlay, base)| {
            let Some(controller) = preview_ctl else {
                return;
            };
            let (Some(_), Some(base)) = (overlay, base) else {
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

    // Clear any router-owned placement draft when Case unmounts so stale drafts
    // never survive teardown into another workspace or scope.
    let drop_bridge = bridge.clone();
    use_drop(move || {
        placement.clear_silent();
        if let Some(preview) = preview_ctl {
            preview.cancel();
        }
        // Effects do not re-run after unmount, so clear the quality toggle
        // explicitly; the renderer would otherwise keep skipping supersample.
        if let Some(bridge) = drop_bridge.as_ref() {
            bridge.set_interactive(false);
        }
    });

    use_effect(use_reactive(
        (
            &scope,
            &current_edit_mode,
            &placement_active_now,
            &placement_scope_matches,
            &snapshot_meta,
        ),
        {
            let runtime = runtime.clone();
            let bridge = bridge.clone();
            let sync_state = sync_state.clone();
            move |(scope, edit_val, placement_active, scope_matches, _meta)| {
                let mut state = sync_state.borrow_mut();
                let scope_switched = state.last_scope.as_ref().is_some_and(|prev| *prev != scope);
                if scope_switched {
                    state.last_scope = Some(scope.clone());
                    if placement_active {
                        state.escape_listener = None;
                        state.last_placement_active = false;
                        state.last_edit_mode = None;
                        drop(state);
                        placement.clear_silent();
                        if matches!(edit_val, Some(0 | 1)) {
                            edit_mode.set(None);
                        }
                        return;
                    }
                } else if state.last_scope.is_none() {
                    state.last_scope = Some(scope.clone());
                }

                let prev_edit = state.last_edit_mode;
                let prev_active = state.last_placement_active;
                state.last_edit_mode = edit_val;
                state.last_placement_active = placement_active;

                if placement_active && !scope_matches {
                    state.escape_listener = None;
                    drop(state);
                    placement.clear_silent();
                    if matches!(edit_val, Some(0 | 1)) {
                        edit_mode.set(None);
                    }
                    return;
                }

                // Direct controller entry syncs edit_mode cleanly without fighting toggles.
                if placement_active && !prev_active {
                    let group = placement.with_session(|s| s.entry_edit_group).unwrap_or(1);
                    if !matches!(edit_val, Some(0 | 1)) {
                        state.last_edit_mode = Some(group);
                        drop(state);
                        edit_mode.set(Some(group));
                    } else {
                        drop(state);
                    }
                    let bridge_esc = bridge.clone();
                    let mut sync_ref = sync_state.borrow_mut();
                    sync_ref.escape_listener = on_escape_key(move || {
                        placement.cancel(
                            Some(transient_signal),
                            bridge_esc.as_ref(),
                            Some(edit_mode),
                        );
                    });
                    return;
                }

                // Direct controller cancel/apply clears Escape listener.
                if !placement_active && prev_active {
                    state.escape_listener = None;
                    if matches!(edit_val, Some(0 | 1)) {
                        state.last_edit_mode = None;
                        drop(state);
                        edit_mode.set(None);
                        return;
                    }
                }

                // Toolbar toggle into Gasket(0) or Mount(1) enters placement draft mode.
                if matches!(edit_val, Some(0 | 1))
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
                        let bridge_esc = bridge.clone();
                        let mut sync_ref = sync_state.borrow_mut();
                        sync_ref.last_placement_active = true;
                        sync_ref.escape_listener = on_escape_key(move || {
                            placement.cancel(
                                Some(transient_signal),
                                bridge_esc.as_ref(),
                                Some(edit_mode),
                            );
                        });
                    } else {
                        let mut sync_ref = sync_state.borrow_mut();
                        sync_ref.last_edit_mode = None;
                        sync_ref.last_placement_active = false;
                        sync_ref.escape_listener = None;
                        drop(sync_ref);
                        edit_mode.set(None);
                    }
                    return;
                }

                // Toolbar toggle off exits placement draft mode and restores camera/visibility.
                if edit_val.is_none() && matches!(prev_edit, Some(0 | 1)) && placement_active {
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
    use_drop({
        let sync_state = sync_state.clone();
        move || {
            sync_state.borrow_mut().escape_listener = None;
        }
    });

    let focus_request = exact_scene.as_ref().and_then(|scene| {
        let layer = selection.layer.read();
        let id = layer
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
    let placement_session = placement
        .with_session(|session| (session.scope == scope).then(|| session.clone()))
        .flatten();
    let handles = if let Some(session) = placement_session.as_ref() {
        exact_scene
            .as_ref()
            .or(displayed_scene.as_ref())
            .map_or_else(Vec::new, |scene| {
                crate::case_handles::project_placement_handles(
                    scene,
                    &session.draft,
                    &session.evaluations,
                    &session.config,
                )
            })
    } else {
        exact_scene.as_ref().map_or_else(Vec::new, |scene| {
            let settings = mechanical_settings
                .as_ref()
                .filter(|settings| settings.is_editable_for(&scene.scope, &scene.snapshot));
            crate::case_handles::project_handles(
                scene,
                settings.is_some(),
                settings.and_then(MechanicalSettingsState::configuration),
            )
        })
    };
    let gesture = use_hook(|| Rc::new(RefCell::new(CaseDrag::default())));
    let mut handle_preview = use_signal(|| None::<Vec<ViewerHandle>>);
    let mut gesture_message = use_signal(|| None::<String>);
    let placement_live_cache = use_hook(|| Rc::new(RefCell::new(PlacementLiveCache::default())));
    let companion_half = placement_session.as_ref().and_then(|session| {
        let identity = session.companion_identity.as_ref()?;
        let scope = Scope {
            session_epoch: session.scope.session_epoch,
            scope_epoch: session.scope.scope_epoch,
            document_id: session.scope.document_id.clone(),
            board_id: identity.board_id.clone(),
            instance_id: Some(identity.half_id.clone()),
        };
        Some((identity.clone(), scope))
    });
    let companion_scene =
        use_companion_scene(&runtime, companion_half.as_ref().map(|(_, scope)| scope));
    let (placement_live_frame, placement_callout, companion_source, selected_ids) =
        if let Some(session) = placement_session.as_ref() {
            let (buffers, callout) = build_placement_live_frame(
                &mut placement_live_cache.borrow_mut(),
                &session.evaluations,
                session.mirror_transform,
                &session.part_references,
                session.selected_id.as_deref(),
            );
            // A half without a scene cannot project, so it joins once meshed.
            let companion =
                companion_half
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
            (Some(Rc::new(buffers)), callout, companion, selected)
        } else {
            // Outside placement mode only a handle drag in flight has proxies.
            let instant = placement
                .with_instant(|session| {
                    (live_preview && session.scope == scope).then(|| {
                        build_placement_live_frame(
                            &mut placement_live_cache.borrow_mut(),
                            &session.evaluations,
                            session.mirror_transform,
                            &session.part_references,
                            None,
                        )
                    })
                })
                .flatten();
            match instant {
                Some((buffers, callout)) => (Some(Rc::new(buffers)), callout, None, Vec::new()),
                None => {
                    placement_live_cache.borrow_mut().clear();
                    (None, None, None, Vec::new())
                }
            }
        };
    let drag_key = exact_scene.as_ref().map(Rc::as_ptr);
    let last_drag_key = use_hook(|| Rc::new(RefCell::new(drag_key)));
    use_effect(use_reactive(&drag_key, {
        let gesture = gesture.clone();
        let last_drag_key = last_drag_key.clone();
        move |next_key| {
            let mut prev = last_drag_key.borrow_mut();
            if *prev != next_key {
                *prev = next_key;
                retire_drag(&gesture, placement);
                handle_preview.set(None);
                gesture_message.set(None);
            }
        }
    }));
    use_drop({
        let gesture = gesture.clone();
        move || {
            retire_drag(&gesture, placement);
        }
    });
    // Live render snapshot for the stable signal callbacks below. Refreshed
    // every render; `on_signal`/`on_display_change` read it through
    // `use_callback` so the prop identities never churn while always seeing
    // the latest scene, settings and preview toggle (zero `Callback::new` in
    // render bodies).
    struct SignalLive {
        runtime: Rc<Runtime>,
        instance_selection: InstanceSelection,
        selection_adapter: SelectionAdapter,
        selection: CaseSelection,
        displayed_scene: Option<Rc<CadScene>>,
        exact_scene: Option<Rc<CadScene>>,
        preview: Option<Rc<NativePreviewSnapshot>>,
        handles: Vec<ViewerHandle>,
        settings: Option<MechanicalSettingsState>,
        live_preview: bool,
        is_parametric_overlay: bool,
    }
    impl SignalLive {
        fn is_current(&self, identity: &ViewerIdentity) -> bool {
            match self.displayed_scene.as_ref() {
                Some(scene) => {
                    // Read-only projection without cloning the whole `ReadModel`.
                    let current = self.runtime.with_model(|model| {
                        let owner = ScopedOwner::new(
                            identity.scope.clone(),
                            identity.snapshot_token,
                            identity.revision,
                        );
                        let accepted_current =
                            owner.is_current(Some(&scene.scope), Some(&scene.snapshot), None)
                                && owner.is_current(
                                    self.runtime.scope().as_ref(),
                                    model.accepted.as_ref(),
                                    None,
                                );
                        (accepted_current, self.instance_selection.is_current(model))
                    });
                    if !(current.0 && current.1) {
                        return false;
                    }
                    // An active parametric overlay rides on a warm Exact scene
                    // with the same token; accepted currency above already
                    // guards staleness, so viewer events stay accepted.
                    if self.is_parametric_overlay && !scene.is_exact() {
                        return true;
                    }
                    let retained = self.runtime.cad_scene();
                    if scene.is_exact() {
                        retained.is_some_and(|current| Rc::ptr_eq(&current, scene))
                    } else {
                        retained.is_none_or(|current| {
                            !current.is_exact() || current.token != scene.token
                        })
                    }
                }
                None => self.preview.as_ref().is_some_and(|preview| {
                    identity.scope.same_location(&preview.owner.scope)
                        && identity.snapshot_token == preview.owner.snapshot_token
                        && self.runtime.native_case_preview().is_some_and(|current| {
                            current.owner == preview.owner
                                && Rc::ptr_eq(&current.lease, &preview.lease)
                        })
                }),
            }
        }
    }
    let live = use_hook(|| {
        Rc::new(RefCell::new(SignalLive {
            runtime: runtime.clone(),
            instance_selection,
            selection_adapter: selection_adapter.clone(),
            selection,
            displayed_scene: None,
            exact_scene: None,
            preview: None,
            handles: Vec::new(),
            settings: None,
            live_preview: false,
            is_parametric_overlay: false,
        }))
    });
    *live.borrow_mut() = SignalLive {
        runtime: runtime.clone(),
        instance_selection,
        selection_adapter: selection_adapter.clone(),
        selection,
        displayed_scene: displayed_scene.clone(),
        exact_scene: exact_scene.clone(),
        preview: preview.clone(),
        handles: handles.clone(),
        settings: mechanical_settings.clone(),
        live_preview,
        is_parametric_overlay,
    };
    let signal_live = live.clone();
    let on_signal = use_callback(move |event: ScopedViewerSignal| {
        let live_ref = signal_live.borrow();
        if !event.is_current() || !live_ref.is_current(&event.identity) {
            return;
        }
        if let ViewerSignalKind::Picked(id) = &event.kind
            && let Some(preview) = live_ref.preview.as_ref()
            && select_native_preview_model(
                &live_ref.runtime,
                live_ref.instance_selection,
                &live_ref.selection_adapter,
                preview,
                &event.identity,
                id,
            )
        {
            return;
        }
        if let ViewerSignalKind::Failed(message) = event.kind {
            live_ref.runtime.report(message);
            return;
        }
        match event.kind {
            ViewerSignalKind::Picked(id) | ViewerSignalKind::LayerSelected(id) => {
                if let Some(scene) = live_ref
                    .displayed_scene
                    .as_ref()
                    .filter(|scene| is_layer(scene, &id))
                {
                    live_ref
                        .selection
                        .select_layer(scene.scope.clone(), id.clone());
                    if placement.is_active_for(&scene.scope)
                        && let Some(support_id) = picked_gasket_support_id(&id)
                    {
                        placement.select_item(Some(support_id.to_owned()));
                    }
                } else if let Some(scene) = live_ref.displayed_scene.as_ref()
                    && placement.is_active_for(&scene.scope)
                    && let Some(support_id) = picked_gasket_support_id(&id)
                    && placement.candidate(support_id).is_some_and(|candidate| {
                        matches!(candidate.item, PlacementItem::GasketSupport { .. })
                    })
                {
                    placement.select_item(Some(support_id.to_owned()));
                    live_ref
                        .selection
                        .select_layer(scene.scope.clone(), format!("gasket:{support_id}:lower"));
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
                            selection: live_ref.selection,
                            runtime: &live_ref.runtime,
                            live_preview: live_ref.live_preview,
                            placement,
                        },
                        phase,
                        &handle_id,
                        point,
                    );
                }
            }
            _ => {}
        }
    });
    let on_display_change = use_callback(move |event: ScopedDisplayChange| {
        let live_ref = live.borrow();
        if event.is_current() && live_ref.is_current(&event.identity) {
            live_ref
                .selection
                .save_display(&event.identity.scope, event.display);
        }
    });
    let mechanical_for_scene = exact_scene.as_ref().and(mechanical_settings.as_ref());
    let toolbar_extra = if placement_session.is_some() {
        None
    } else {
        case_edit_extra(
            &selected_layer,
            mechanical_for_scene,
            edit_mode(),
            runtime.clone(),
            exact_scene.clone(),
        )
    };
    let gesture_message = (|| {
        if let Some(priority) =
            resolve_placement_priority_message(placement_session.as_ref(), placement.error())
        {
            return Some(priority);
        }
        gesture_message()
    })();
    // Case is 3D-only: the viewport always fills the 3D stage layer while
    // keycap feedback and collision findings stay non-overlapping siblings
    // below it inside `section[aria-label="Case assembly"]`.
    let stage = boardstudio_web_ui_shared::canvas_surface::stage_layer_attrs(
        boardstudio_web_ui_shared::canvas_surface::StageMode::Mode3D,
    );
    let mut displayed_callout = use_signal(|| None::<LiveCallout>);
    if *displayed_callout.peek() != placement_callout {
        displayed_callout.set(placement_callout);
    }
    let live_callout_overlay: Option<Element> = Some(rsx! {
        CaseLiveCalloutOverlay { callout: displayed_callout }
    });
    let bridge_kbd = bridge.clone();
    let placement_stage_active = placement_session.is_some();
    let onkeydown = use_callback(move |event: KeyboardEvent| {
        if !placement.is_active() {
            return;
        }
        let key = event.key().to_string();
        let shift = event.modifiers().shift();
        if placement.handle_keydown(
            &key,
            shift,
            Some(transient_signal),
            bridge_kbd.as_ref(),
            Some(edit_mode),
        ) {
            event.prevent_default();
            event.stop_propagation();
        }
    });
    rsx! {
        div {
            id: "{stage.id}",
            class: "{stage.class}",
            "data-stage-mode": "{stage.data_stage_mode}",
            tabindex: if placement_stage_active { Some("0") } else { None },
            onkeydown,
            Viewport3D {
                source: ViewportSource::Case(CaseViewerSource {
                    scene: displayed_scene,
                    preview: preview.clone(),
                    toolbar_extra,
                    edit_labels: vec![],
                    edit_mode: Some(edit_mode),
                    handle_source: exact_scene.clone(),
                    handles: handles.iter().map(crate::case_handles::viewport_handle).collect(),
                    handle_preview: exact_scene.as_ref().and(handle_preview())
                        .map(|preview| preview.iter().map(crate::case_handles::viewport_handle).collect()),
                    gesture_message,
                    selected_reference,
                }),
                keycaps_preview,
                model_rows: model_rows.clone(),
                selected_layer,
                selected_ids,
                live_preview: placement_live_frame,
                display,
                resolved_theme: theme,
                on_signal,
                on_display_change,
                focus_request,
                external_transient: Some(transient_signal),
                hide_inline_toolbar,
                companion: companion_source,
                overlay: live_callout_overlay,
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
            let layer = selection.layer_id(&source.scope);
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
        crate::objects::context_for_part(model, &part_id)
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

/// Case's `toolbar_extra` for `<Viewport3D />`: the unlink action for the
/// selected gasket support, shown while the gasket edit mode is active.
fn case_edit_extra(
    selected_layer: &str,
    settings: Option<&MechanicalSettingsState>,
    edit_mode: Option<usize>,
    runtime: Rc<Runtime>,
    scene: Option<Rc<CadScene>>,
) -> Option<Element> {
    if edit_mode != Some(0) {
        return None;
    }
    let gasket_supports = settings
        .and_then(|settings| settings.scene.as_ref())
        .map(|scene| &scene.gasket_supports);
    let selected_support = gasket_supports.and_then(|supports| {
        let id = mechanical_settings::gasket_support_id(selected_layer)?;
        supports
            .iter()
            .find(|support| !support.is_previous && support.id == id)
    });
    let unlink = selected_support.zip(settings).zip(gasket_supports).map(
        |((support, settings), supports)| {
            let settings = settings.clone();
            let physical_member = settings
                .identity()
                .and_then(|owner| owner.scope.instance_id.as_ref())
                .filter(|_| support.mirror_axis.is_none() && support.pair_id.is_some());
            let patch = if let Some(instance_id) = physical_member {
                mechanical_settings::MechanicalSettingsPatch::Pair(PairChange::MakeFeatureLocal {
                    feature_id: support.id.clone(),
                    instance_id: instance_id.clone(),
                })
            } else {
                let anchors = supports
                    .iter()
                    .filter(|candidate| {
                        candidate.id == support.id
                            || support.pair_id.as_deref() == Some(candidate.id.as_str())
                            || candidate.pair_id.as_deref() == Some(support.id.as_str())
                    })
                    .map(mechanical_settings::MechanicalGasketSupportRow::saved_anchor)
                    .collect();
                mechanical_settings::MechanicalSettingsPatch::GasketSupport(
                    GasketSupportChange::Unlink {
                        support_id: support.id.clone(),
                        pair_id: support.pair_id.clone(),
                        anchors,
                    },
                )
            };
            let field_id = patch.field_id();
            let feedback = settings
                .feedback
                .read()
                .iter()
                .rev()
                .find(|feedback| feedback.field_id == field_id)
                .filter(|feedback| {
                    feedback.state == mechanical_settings::MechanicalSettingsFeedbackState::Failed
                })
                .map(|feedback| {
                    feedback
                        .message
                        .clone()
                        .unwrap_or_else(|| "The support could not be unlinked.".into())
                });
            let unlinked = support.unlinked;
            let disabled = settings
                .status
                .as_ref()
                .is_none_or(|status| !status.editable)
                || unlinked
                || support.pair_id.is_none();
            let on_click = move |_| {
                // Read-only projection without cloning the whole `ReadModel`.
                let current = runtime.with_model(|model| {
                    settings.identity().is_some_and(|identity| {
                        identity.is_current(runtime.scope().as_ref(), model.accepted.as_ref(), None)
                    })
                }) && scene.as_ref().is_some_and(|scene| {
                    runtime
                        .cad_scene()
                        .is_some_and(|current| Rc::ptr_eq(&current, scene))
                });
                if current {
                    settings.submit_patch(patch.clone());
                }
            };
            rsx! {
                Button { variant: ButtonVariant::Secondary,
                    class: "max-[960px]:min-h-11 [@media(pointer:coarse)]:min-h-11",
                    disabled, onclick: on_click, "Unlink selected support"
                }
                if let Some(message) = feedback { p { role: "alert", "{message}" } }
                if unlinked { p { "This gasket is unlinked from its pair." } }
            }
        },
    );
    Some(match unlink {
        Some(unlink) => unlink,
        None => rsx! { p { "Select a gasket in Objects to unlink its mirrored support pair." } },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case_generation_lifecycle::CaseSceneFidelity;
    use crate::runtime::CollisionCheckInput;
    use boardstudio_application::SnapshotToken;
    use boardstudio_model::model::Vec2;
    use boardstudio_web_runtime::captured_case::resolved_mechanical_cached;
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config, new_native_runtime};
    use dioxus::core::{ScopeId, VirtualDom};
    use std::cell::Cell;

    #[derive(Default)]
    struct Scenes {
        live_preview: Cell<bool>,
        allow_draft_over_stale: Cell<bool>,
        displayed: RefCell<Option<Rc<CadScene>>>,
        exact: RefCell<Option<Rc<CadScene>>>,
    }

    fn scene_host() -> Element {
        let runtime = use_context::<Rc<Runtime>>();
        let scenes = use_context::<Rc<Scenes>>();
        let scope = runtime.scope().unwrap();
        let snapshot = runtime.model().accepted.unwrap();
        let owner = ScopedOwner::capture(&snapshot, scope.clone());
        // Natively the runtime stands in for the worker, meshes included.
        let (assembly, _) = runtime
            .resolve_accepted_mechanical_settings(snapshot, scope.clone())
            .unwrap();
        let (displayed, exact) = use_case_scenes(
            &runtime,
            Some(&scope),
            runtime.cad_scene(),
            scenes.live_preview.get(),
            scenes.allow_draft_over_stale.get(),
            Some((&owner, &assembly)),
        );
        *scenes.displayed.borrow_mut() = displayed;
        *scenes.exact.borrow_mut() = exact;
        rsx! {}
    }

    /// Poll the runtime's queued tasks once, as the browser's microtask queue would.
    fn run_queued_tasks(dom: &mut VirtualDom) {
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        let mut work = std::pin::pin!(dom.wait_for_work());
        let _ = std::future::Future::poll(work.as_mut(), &mut cx);
    }

    fn overlay_test_scene(token: u64, revision: u64, fidelity: CaseSceneFidelity) -> Rc<CadScene> {
        use boardstudio_application::{AcceptedSnapshot, SessionEpoch};
        use boardstudio_model::model::{PreparedCaseAssemblyIR, ProjectDoc};
        use boardstudio_web_runtime::test_support::empty_scene;
        use std::sync::Arc;
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "doc".into(),
            board_id: "main".into(),
            instance_id: None,
        };
        let mut document = ProjectDoc::empty("doc", "Doc");
        document.revision = revision;
        let snapshot = AcceptedSnapshot {
            token: SnapshotToken(token),
            session_epoch: SessionEpoch(1),
            document: Arc::new(document),
            scene: empty_scene(revision),
        };
        Rc::new(CadScene {
            scope,
            token: snapshot.token,
            snapshot,
            result: Default::default(),
            prepared: Rc::new(PreparedCaseAssemblyIR {
                revision,
                bodies: Vec::new(),
            }),
            physical_fingerprint: None,
            mechanical: None,
            fidelity,
            contours: Rc::from([]),
        })
    }

    #[test]
    fn parametric_overlay_supersede_gates_on_scrub_and_token() {
        use crate::case_generation_lifecycle::CaseSceneFidelity;
        // (a) Active scrub on a warm Exact scene displays the overlay.
        let exact = overlay_test_scene(7, 3, CaseSceneFidelity::Exact);
        let overlay = overlay_test_scene(7, 3, CaseSceneFidelity::FastPreview);
        assert!(!is_overlay_superseded(Some(&exact), &overlay, true));
        // (b) Post-commit rekeyed overlay with new token stays displayed
        // while the old Exact scene is still present.
        let rekeyed = overlay_test_scene(8, 4, CaseSceneFidelity::FastPreview);
        assert!(!is_overlay_superseded(Some(&exact), &rekeyed, false));
        // (c) Once the new revision's Exact scene arrives with matching
        // token and no active scrub, the overlay yields cleanly.
        let new_exact = overlay_test_scene(8, 4, CaseSceneFidelity::Exact);
        assert!(is_overlay_superseded(Some(&new_exact), &rekeyed, false));
        // No settled scene never supersedes.
        assert!(!is_overlay_superseded(None, &rekeyed, false));
    }

    #[test]
    fn draft_scene_is_built_once_per_input_change() {
        let runtime = new_native_runtime();
        let document = TestDoc::new("case-draft-single-build")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80., y: 60. })
            .with(|doc| doc.mechanical = Some(default_mech_config("board")))
            .build();
        runtime.open_project(document).unwrap();
        let scenes = Rc::new(Scenes::default());
        let mut dom = VirtualDom::new(scene_host);
        dom.provide_root_context(runtime.clone());
        dom.provide_root_context(scenes.clone());
        dom.rebuild_to_vec();
        assert!(
            scenes.displayed.borrow().is_none(),
            "no draft without live preview"
        );

        scenes.live_preview.set(true);
        dom.mark_dirty(ScopeId::APP);
        dom.render_immediate_to_vec();
        let draft = scenes
            .displayed
            .borrow()
            .clone()
            .expect("live preview builds a draft");

        // Dioxus recomputes a dirtied memo on read and again on its update task.
        // The second pass must hand back the same scene, not a fresh `Rc` that
        // re-projects the viewport for an identical draft.
        run_queued_tasks(&mut dom);
        dom.render_immediate_to_vec();
        assert!(Rc::ptr_eq(
            scenes.displayed.borrow().as_ref().unwrap(),
            &draft
        ));
    }

    #[test]
    fn draft_is_display_only_and_current_exact_scene_replaces_it() {
        use boardstudio_model::model::{HardwareConfiguration, PhysicalBoardInstance};

        let runtime = new_native_runtime();
        let document = TestDoc::new("case-draft-isolation")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80., y: 60. })
            .with(|doc| {
                doc.mechanical = Some(default_mech_config("board"));
                doc.hardware = Some(HardwareConfiguration {
                    instances: vec![PhysicalBoardInstance {
                        id: "left".into(),
                        name: "Left".into(),
                        board_id: "board".into(),
                        half: "left".into(),
                        role: String::new(),
                        flipped: false,
                        controller_part_id: None,
                        mechanical: Some(default_mech_config("board")),
                        mechanical_disabled: false,
                        construction_ownership: Default::default(),
                        mechanical_identity_reservation: None,
                    }],
                    ..Default::default()
                });
            })
            .build();
        runtime.open_project(document).unwrap();
        let scenes = Rc::new(Scenes::default());
        scenes.live_preview.set(true);
        let mut dom = VirtualDom::new(scene_host);
        dom.provide_root_context(runtime.clone());
        dom.provide_root_context(scenes.clone());
        dom.rebuild_to_vec();

        let draft = scenes
            .displayed
            .borrow()
            .clone()
            .expect("live preview builds a draft");
        assert!(draft.is_fast_preview());
        assert!(
            scenes.exact.borrow().is_none(),
            "handles and collisions have no source"
        );
        assert!(crate::case_handles::project_handles(&draft, true, None).is_empty());
        assert!(!runtime.collision_check_ready(&CollisionCheckInput::new(
            draft.clone(),
            None,
            None
        )));
        assert!(runtime.cad_scene().is_none());
        let mut rerender = || {
            dom.mark_dirty(ScopeId::APP);
            dom.render_immediate_to_vec();
            scenes.displayed.borrow().clone().unwrap()
        };
        assert!(Rc::ptr_eq(&rerender(), &draft));

        let mut previous = (*draft).clone();
        previous.fidelity = CaseSceneFidelity::Exact;
        previous.token = SnapshotToken(previous.token.0 - 1);
        previous.snapshot.token = previous.token;
        let previous = Rc::new(previous);
        runtime.set_cad_scene_test(Some(previous.clone()));
        assert!(Rc::ptr_eq(&rerender(), &previous));
        assert!(scenes.exact.borrow().is_none());
        assert!(Rc::ptr_eq(&runtime.cad_scene().unwrap(), &previous));

        scenes.live_preview.set(false);
        assert!(Rc::ptr_eq(&rerender(), &previous));
        assert!(scenes.exact.borrow().is_none());
        scenes.live_preview.set(true);
        assert!(Rc::ptr_eq(&rerender(), &previous));

        // When the next edit settles as blocked or failed, live preview falls back
        // to the draft for the new snapshot instead of keeping stale geometry.
        scenes.allow_draft_over_stale.set(true);
        let fallback_draft = rerender();
        assert!(fallback_draft.is_fast_preview());
        assert!(scenes.exact.borrow().is_none());
        scenes.allow_draft_over_stale.set(false);

        let exact = Rc::new(CadScene {
            fidelity: CaseSceneFidelity::Exact,
            ..(*draft).clone()
        });
        runtime.set_cad_scene_test(Some(exact.clone()));
        assert!(Rc::ptr_eq(&rerender(), &exact));
        assert!(Rc::ptr_eq(scenes.exact.borrow().as_ref().unwrap(), &exact));
        assert!(runtime.collision_check_ready(&CollisionCheckInput::new(
            exact.clone(),
            None,
            None
        )));

        runtime
            .navigate("board".into(), Some("left".into()))
            .unwrap();
        let instance_scene = rerender();
        assert!(instance_scene.is_fast_preview());
        assert_eq!(instance_scene.scope.instance_id.as_deref(), Some("left"));
        assert!(scenes.exact.borrow().is_none());

        runtime.navigate("board".into(), None).unwrap();
        let rebound = rerender();
        assert!(rebound.is_exact());
        assert!(rebound.scope.instance_id.is_none());
        assert_ne!(rebound.scope.scope_epoch, exact.scope.scope_epoch);
        assert!(Rc::ptr_eq(&rebound.prepared, &exact.prepared));
    }

    #[test]
    fn companion_half_is_served_from_worker_meshes_without_a_page_resolve() {
        use boardstudio_core_mechanical::mechanical::ClosureProposalCache;
        use boardstudio_web_host::accepted_mechanical::preview_bodies_packet;
        use boardstudio_web_runtime::captured_case::{
            captured_case_inputs_cached, mechanical_request, publish_mechanical_resolution,
            publish_preview_packet, try_resolved_mechanical_cached,
        };

        let runtime = new_native_runtime();
        let document = TestDoc::new("case-companion-preview")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80., y: 60. })
            .with(|doc| doc.mechanical = Some(default_mech_config("board")))
            .build();
        runtime.open_project(document).unwrap();
        let accepted = runtime.model().accepted.unwrap();
        let scope = runtime.scope().unwrap();
        assert!(runtime.case_fast_preview(&scope).is_none());
        assert!(
            try_resolved_mechanical_cached(&accepted, &scope).is_none(),
            "reading the preview never resolves on the page"
        );

        // The worker's side of the request.
        let captured = captured_case_inputs_cached(&accepted, &scope).unwrap();
        let resolution = mechanical_request(&accepted, &scope, &captured)
            .unwrap()
            .resolve_frame(&mut ClosureProposalCache::default())
            .unwrap();
        let packet = preview_bodies_packet(&resolution.assembly).unwrap();
        let (assembly, _) = publish_mechanical_resolution(&accepted, &scope, resolution).unwrap();

        // An empty packet (a body the mesher rejected) publishes no scene.
        publish_preview_packet(&accepted, &scope, &[]).unwrap();
        assert!(runtime.case_fast_preview(&scope).is_none());

        publish_preview_packet(&accepted, &scope, &packet).unwrap();
        let scene = runtime.case_fast_preview(&scope).unwrap();
        assert!(scene.is_fast_preview() && !scene.is_exact());
        assert_eq!(scene.result.bodies.len(), assembly.case.bodies.len());
        assert!(!scene.contours.is_empty());
        assert!(runtime.cad_scene().is_none(), "never retained as output");
    }

    #[test]
    fn placement_drag_updates_draft_in_place_without_committing_on_pointerup() {
        use crate::case_handles::{ViewerHandle, ViewerHandleTarget};
        use crate::shared_viewer::{HandleGesturePhase, Viewport3dQueries};
        use boardstudio_core_mechanical::mechanical::change::MountCollection as Collection;
        use boardstudio_model::model::{Mount, MountKind};

        let runtime = new_native_runtime();
        let mut mech = default_mech_config("board");
        mech.mounts = vec![Mount {
            id: "m1".into(),
            kind: MountKind::Boss,
            at: Vec2 { x: 20.0, y: 20.0 },
            hole_diameter: 2.2,
            boss_diameter: Some(4.5),
            height: Some(3.0),
        }];
        let document = TestDoc::new("case-placement-drag")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
            .with(|doc| doc.mechanical = Some(mech))
            .build();
        runtime.open_project(document).unwrap();
        let scope = runtime.scope().unwrap();
        let accepted = runtime.model().accepted.unwrap();
        let initial_rev = accepted.document.revision;
        let (assembly, _) =
            resolved_mechanical_cached(&accepted, &scope).expect("resolved mechanical");
        let scene = Rc::new(CadScene {
            scope: scope.clone(),
            token: accepted.token,
            snapshot: accepted.clone(),
            result: Default::default(),
            prepared: Rc::new(boardstudio_model::model::PreparedCaseAssemblyIR {
                revision: accepted.document.revision,
                bodies: vec![],
            }),
            physical_fingerprint: None,
            mechanical: Some(Rc::new((*assembly).clone())),
            fidelity: CaseSceneFidelity::Exact,
            contours: Rc::from([]),
        });

        type Bag = (
            PlacementDraftController,
            Signal<TransientView>,
            Signal<Option<String>>,
            Signal<Option<Vec<ViewerHandle>>>,
            CaseSelection,
            Viewport3dControlBridge,
            u64,
        );
        fn app() -> Element {
            let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
            let controller = use_placement_draft_controller();
            let transient = use_signal(TransientView::default);
            let gesture_msg = use_signal(|| None::<String>);
            let handle_preview = use_signal(|| None::<Vec<ViewerHandle>>);
            let selection = CaseSelection {
                layer: use_signal(|| None),
                display: use_signal(std::collections::BTreeMap::new),
            };
            let bridge = Viewport3dControlBridge::default();
            let reg = bridge.register_viewport(Viewport3dQueries {
                dispatch: Rc::new(|_| {}),
                project_points: Rc::new(|_| Vec::new()),
                canvas_css_size: Rc::new(|| (800.0, 600.0)),
                pick_at_client: Rc::new(|_, _| None),
                point_on_plane_at_client: Rc::new(|_, _, _| None),
                camera_pose: Rc::new(|| Some([0.0, 0.0, 40.0, 0.0, 0.0, 1.0, 1.0])),
            });
            *slot.borrow_mut() = Some((
                controller,
                transient,
                gesture_msg,
                handle_preview,
                selection,
                bridge,
                reg,
            ));
            rsx! {}
        }

        let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(app);
        dom.provide_root_context(bag_slot.clone());
        dom.rebuild_to_vec();

        let (controller, transient_sig, gesture_msg, handle_preview, selection, bridge, _reg) =
            bag_slot.borrow().as_ref().unwrap().clone();

        controller
            .enter(
                &runtime,
                &scope,
                1,
                Some(transient_sig),
                Some(&bridge),
                None,
            )
            .unwrap();

        let handles = vec![ViewerHandle {
            id: "case-mount:suspension/m1".into(),
            x: 20.0,
            y: 20.0,
            z: 1.0,
            tangent_x: 1.0,
            tangent_y: 0.0,
            normal_x: 0.0,
            normal_y: 1.0,
            length: 7.5,
            invalid: false,
            target: ViewerHandleTarget::Mount {
                owner: Collection::Suspension,
                mount_id: "m1".into(),
            },
        }];
        let gesture = Rc::new(RefCell::new(CaseDrag::default()));
        let identity = ViewerIdentity {
            scope: scope.clone(),
            snapshot_token: accepted.token,
            revision: accepted.document.revision,
            renderer_sequence: 1,
        };
        let make_ctx = || CaseGestureContext {
            scene: &scene,
            identity: &identity,
            settings: None,
            handles: &handles,
            gesture: &gesture,
            preview: handle_preview,
            message: gesture_msg,
            selection,
            runtime: &runtime,
            live_preview: true,
            placement: controller,
        };

        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::Start,
            "case-mount:suspension/m1",
            Some([20.0, 20.0, 0.0]),
        );
        assert_eq!(controller.selected_id().as_deref(), Some("m1"));
        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::Move,
            "case-mount:suspension/m1",
            Some([34.5, 22.0, 0.0]),
        );
        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::End,
            "case-mount:suspension/m1",
            Some([35.0, 22.0, 0.0]),
        );
        // Must update draft in-place without committing to Runtime!
        let m1_after_end = controller.candidate("m1").unwrap();
        assert!((m1_after_end.item.at().x - 35.0).abs() < 1e-6);
        assert!((m1_after_end.item.at().y - 22.0).abs() < 1e-6);
        assert!(controller.is_active());
        assert_eq!(
            runtime.model().accepted.as_ref().unwrap().document.revision,
            initial_rev
        );

        // Start -> Move -> Cancel restores only the dragged item inside the open session.
        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::Start,
            "case-mount:suspension/m1",
            Some([35.0, 22.0, 0.0]),
        );
        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::Move,
            "case-mount:suspension/m1",
            Some([42.0, 28.0, 0.0]),
        );
        assert!((controller.candidate("m1").unwrap().item.at().x - 42.0).abs() < 1e-6);
        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::Cancel,
            "case-mount:suspension/m1",
            None,
        );
        assert!(controller.is_active());
        assert!((controller.candidate("m1").unwrap().item.at().x - 35.0).abs() < 1e-6);
        assert!((controller.candidate("m1").unwrap().item.at().y - 22.0).abs() < 1e-6);
    }

    #[test]
    fn magnetic_rail_pointer_drag_updates_draft_on_track_and_cancel_restores() {
        use crate::case_handles::ViewerHandleTarget;
        use crate::shared_viewer::{HandleGesturePhase, Viewport3dQueries};
        use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementItem;
        use boardstudio_model::model::{
            CaseClosureSpec, EnclosureArchitecture, GasketCarrier, GasketCompressionSpec,
            GasketStyle, PlateMode,
        };

        let runtime = new_native_runtime();
        let mut mech = default_mech_config("board");
        mech.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::default_magnetic_rails(),
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        let document = TestDoc::new("case-rail-drag")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
            .with(|doc| doc.mechanical = Some(mech))
            .build();
        runtime.open_project(document).unwrap();
        let scope = runtime.scope().unwrap();
        let accepted = runtime.model().accepted.unwrap();
        let initial_rev = accepted.document.revision;
        let (assembly, _) =
            resolved_mechanical_cached(&accepted, &scope).expect("resolved mechanical");
        let scene = Rc::new(CadScene {
            scope: scope.clone(),
            token: accepted.token,
            snapshot: accepted.clone(),
            result: Default::default(),
            prepared: Rc::new(boardstudio_model::model::PreparedCaseAssemblyIR {
                revision: accepted.document.revision,
                bodies: vec![],
            }),
            physical_fingerprint: None,
            mechanical: Some(Rc::new((*assembly).clone())),
            fidelity: CaseSceneFidelity::Exact,
            contours: Rc::from([]),
        });

        type Bag = (
            PlacementDraftController,
            Signal<TransientView>,
            Signal<Option<String>>,
            Signal<Option<Vec<ViewerHandle>>>,
            CaseSelection,
            Viewport3dControlBridge,
            u64,
        );
        fn app() -> Element {
            let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
            let controller = use_placement_draft_controller();
            let transient = use_signal(TransientView::default);
            let gesture_msg = use_signal(|| None::<String>);
            let handle_preview = use_signal(|| None::<Vec<ViewerHandle>>);
            let selection = CaseSelection {
                layer: use_signal(|| None),
                display: use_signal(std::collections::BTreeMap::new),
            };
            let bridge = Viewport3dControlBridge::default();
            let reg = bridge.register_viewport(Viewport3dQueries {
                dispatch: Rc::new(|_| {}),
                project_points: Rc::new(|_| Vec::new()),
                canvas_css_size: Rc::new(|| (800.0, 600.0)),
                pick_at_client: Rc::new(|_, _| None),
                point_on_plane_at_client: Rc::new(|_, _, _| None),
                camera_pose: Rc::new(|| Some([0.0, 0.0, 40.0, 0.0, 0.0, 1.0, 1.0])),
            });
            *slot.borrow_mut() = Some((
                controller,
                transient,
                gesture_msg,
                handle_preview,
                selection,
                bridge,
                reg,
            ));
            rsx! {}
        }

        let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(app);
        dom.provide_root_context(bag_slot.clone());
        dom.rebuild_to_vec();

        let (controller, transient_sig, gesture_msg, handle_preview, selection, bridge, _reg) =
            bag_slot.borrow().as_ref().unwrap().clone();

        controller
            .enter(
                &runtime,
                &scope,
                1,
                Some(transient_sig),
                Some(&bridge),
                None,
            )
            .unwrap();

        let rail = controller
            .candidates()
            .into_iter()
            .find_map(|c| match c.item {
                PlacementItem::MagneticRail { rail } => Some(rail),
                _ => None,
            })
            .expect("resolved rail");
        let rail_id = rail.id.clone();
        controller
            .set_rail_length(&rail_id, 20.0)
            .expect("set rail length");
        let start_rail = match controller.candidate(&rail_id).unwrap().item {
            PlacementItem::MagneticRail { rail } => rail,
            _ => panic!("expected rail"),
        };

        let handle_id = format!("mag-rail-handle:{rail_id}");
        let handles = vec![ViewerHandle {
            id: handle_id.clone(),
            x: start_rail.channel_center.x as f32,
            y: start_rail.channel_center.y as f32,
            z: 3.8,
            tangent_x: start_rail.tangent.x as f32,
            tangent_y: start_rail.tangent.y as f32,
            normal_x: start_rail.normal.x as f32,
            normal_y: start_rail.normal.y as f32,
            length: start_rail.length as f32,
            invalid: false,
            target: ViewerHandleTarget::MagneticRail {
                rail_id: rail_id.clone(),
            },
        }];
        let gesture = Rc::new(RefCell::new(CaseDrag::default()));
        let identity = ViewerIdentity {
            scope: scope.clone(),
            snapshot_token: accepted.token,
            revision: accepted.document.revision,
            renderer_sequence: 1,
        };
        let make_ctx = || CaseGestureContext {
            scene: &scene,
            identity: &identity,
            settings: None,
            handles: &handles,
            gesture: &gesture,
            preview: handle_preview,
            message: gesture_msg,
            selection,
            runtime: &runtime,
            live_preview: true,
            placement: controller,
        };

        let delta = [
            (start_rail.channel_center.x + start_rail.tangent.x * 5.0) as f32,
            (start_rail.channel_center.y + start_rail.tangent.y * 5.0) as f32,
            3.8,
        ];
        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::Start,
            &handle_id,
            Some([
                start_rail.channel_center.x as f32,
                start_rail.channel_center.y as f32,
                3.8,
            ]),
        );
        assert_eq!(controller.selected_id().as_deref(), Some(rail_id.as_str()));
        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::Move,
            &handle_id,
            Some(delta),
        );
        handle_case_gesture(make_ctx(), HandleGesturePhase::End, &handle_id, Some(delta));

        let moved = controller.candidate(&rail_id).unwrap().item.at();
        assert!(
            (moved.x - start_rail.at.x).hypot(moved.y - start_rail.at.y) > 1.0,
            "drag end must update rail along track"
        );
        assert_eq!(
            runtime.model().accepted.as_ref().unwrap().document.revision,
            initial_rev
        );

        // Start -> Move -> Cancel restores pre-drag rail pose inside the open session.
        let cancel_pt = [
            (start_rail.channel_center.x - start_rail.tangent.x * 4.0) as f32,
            (start_rail.channel_center.y - start_rail.tangent.y * 4.0) as f32,
            3.8,
        ];
        handle_case_gesture(make_ctx(), HandleGesturePhase::Start, &handle_id, None);
        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::Move,
            &handle_id,
            Some(cancel_pt),
        );
        handle_case_gesture(make_ctx(), HandleGesturePhase::Cancel, &handle_id, None);
        let restored = controller.candidate(&rail_id).unwrap().item.at();
        assert!((restored.x - moved.x).abs() < 1e-6);
        assert!((restored.y - moved.y).abs() < 1e-6);
    }

    #[test]
    fn edit_gaskets_viewport_handle_click_selects_without_moving_and_edits_length() {
        use crate::case_handles::ViewerHandleTarget;
        use crate::shared_viewer::{HandleGesturePhase, Viewport3dQueries};
        use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementItem;
        use boardstudio_model::model::{
            CaseClosureSpec, EnclosureArchitecture, GasketCarrier, GasketCompressionSpec,
            GasketStyle, PlateMode,
        };

        let runtime = new_native_runtime();
        let mut mech = default_mech_config("board");
        mech.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::default_screws(),
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        let document = TestDoc::new("case-gasket-handle-edit")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 140.0, y: 80.0 })
            .with(|doc| doc.mechanical = Some(mech))
            .build();
        runtime.open_project(document).unwrap();
        let scope = runtime.scope().unwrap();
        let accepted = runtime.model().accepted.unwrap();
        let (assembly, _) =
            resolved_mechanical_cached(&accepted, &scope).expect("resolved mechanical");
        let scene = Rc::new(CadScene {
            scope: scope.clone(),
            token: accepted.token,
            snapshot: accepted.clone(),
            result: Default::default(),
            prepared: Rc::new(boardstudio_model::model::PreparedCaseAssemblyIR {
                revision: accepted.document.revision,
                bodies: vec![],
            }),
            physical_fingerprint: None,
            mechanical: Some(Rc::new((*assembly).clone())),
            fidelity: CaseSceneFidelity::Exact,
            contours: Rc::from([]),
        });

        type Bag = (
            PlacementDraftController,
            Signal<TransientView>,
            Signal<Option<String>>,
            Signal<Option<Vec<ViewerHandle>>>,
            CaseSelection,
            Viewport3dControlBridge,
            u64,
        );
        fn app() -> Element {
            let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
            let controller = use_placement_draft_controller();
            let transient = use_signal(TransientView::default);
            let gesture_msg = use_signal(|| None::<String>);
            let handle_preview = use_signal(|| None::<Vec<ViewerHandle>>);
            let selection = CaseSelection {
                layer: use_signal(|| None),
                display: use_signal(std::collections::BTreeMap::new),
            };
            let bridge = Viewport3dControlBridge::default();
            let reg = bridge.register_viewport(Viewport3dQueries {
                dispatch: Rc::new(|_| {}),
                project_points: Rc::new(|_| Vec::new()),
                canvas_css_size: Rc::new(|| (800.0, 600.0)),
                pick_at_client: Rc::new(|_, _| None),
                point_on_plane_at_client: Rc::new(|_, _, _| None),
                camera_pose: Rc::new(|| Some([0.0, 0.0, 40.0, 0.0, 0.0, 1.0, 1.0])),
            });
            *slot.borrow_mut() = Some((
                controller,
                transient,
                gesture_msg,
                handle_preview,
                selection,
                bridge,
                reg,
            ));
            rsx! {}
        }

        let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(app);
        dom.provide_root_context(bag_slot.clone());
        dom.rebuild_to_vec();
        let (controller, transient_sig, gesture_msg, handle_preview, selection, bridge, _reg) =
            bag_slot.borrow().as_ref().unwrap().clone();

        controller
            .enter(
                &runtime,
                &scope,
                0,
                Some(transient_sig),
                Some(&bridge),
                None,
            )
            .unwrap();

        let support = controller
            .candidates()
            .into_iter()
            .find_map(|c| match c.item {
                PlacementItem::GasketSupport { support } => Some(support),
                _ => None,
            })
            .expect("resolved gasket support");
        let support_id = support.id.clone();
        let handle_id = format!("gasket-handle:{support_id}");
        let handles = vec![ViewerHandle {
            id: handle_id.clone(),
            x: support.at.x as f32,
            y: support.at.y as f32,
            z: 9.0,
            tangent_x: support.tangent.x as f32,
            tangent_y: support.tangent.y as f32,
            normal_x: support.normal.x as f32,
            normal_y: support.normal.y as f32,
            length: support.length as f32,
            invalid: false,
            target: ViewerHandleTarget::Gasket {
                support_id: support_id.clone(),
            },
        }];
        let gesture = Rc::new(RefCell::new(CaseDrag::default()));
        let identity = ViewerIdentity {
            scope: scope.clone(),
            snapshot_token: accepted.token,
            revision: accepted.document.revision,
            renderer_sequence: 1,
        };
        let make_ctx = || CaseGestureContext {
            scene: &scene,
            identity: &identity,
            settings: None,
            handles: &handles,
            gesture: &gesture,
            preview: handle_preview,
            message: gesture_msg,
            selection,
            runtime: &runtime,
            live_preview: true,
            placement: controller,
        };

        // Pure click (Start -> End at an off-center handle point without Move) selects the
        // gasket handle without jumping its center or pinning it.
        let click_pt = [
            (support.at.x + support.tangent.x * 8.0) as f32,
            (support.at.y + support.tangent.y * 8.0) as f32,
            9.0,
        ];
        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::Start,
            &handle_id,
            Some(click_pt),
        );
        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::End,
            &handle_id,
            Some(click_pt),
        );
        assert_eq!(
            controller.selected_id().as_deref(),
            Some(support_id.as_str())
        );
        assert_eq!(
            selection.layer_id(&scope),
            format!("gasket:{support_id}:lower")
        );
        let after_click = controller.candidate(&support_id).unwrap();
        assert!(!after_click.pinned);
        assert!((after_click.item.at().x - support.at.x).abs() < 1e-6);
        assert!((after_click.item.at().y - support.at.y).abs() < 1e-6);

        // Resizing the selected gasket support updates both projected 3D handle length and live proxy.
        let target_len = if (support.length - 40.0).abs() > 1e-6 {
            40.0
        } else {
            20.0
        };
        controller
            .set_gasket_support_length(&support_id, target_len)
            .expect("valid length update");
        let projected_handles = controller
            .with_session(|session| {
                crate::case_handles::project_placement_handles(
                    &scene,
                    &session.draft,
                    &session.evaluations,
                    &session.config,
                )
            })
            .unwrap();
        let updated_handle = projected_handles
            .iter()
            .find(|h| h.id == handle_id)
            .expect("updated gasket handle");
        assert!((f64::from(updated_handle.length) - target_len).abs() < 1e-4);

        // Picked ID helper resolves compiled, live-proxy, and tadpole gasket IDs.
        assert_eq!(picked_gasket_support_id("gasket:s1:lower"), Some("s1"));
        assert_eq!(
            picked_gasket_support_id("live-proxy:gasket:s1:upper"),
            Some("s1")
        );
        assert_eq!(picked_gasket_support_id("gasket:s1:tadpole"), Some("s1"));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn failed_placement_enter_resets_edit_mode_and_surfaces_error() {
        use crate::cad_presentation::test_support::contains_rendered_text;
        use crate::shared_viewer::CaseDisplay;
        use crate::{ResolvedAppearance, WorkspaceState, use_test_case_generation_state};
        use boardstudio_web_ui_model::{Workspace, store::use_app_store_test_provider};

        // Build a synthetic displayed scene while keeping the runtime empty (no accepted
        // project) so `MountedCanvas` renders the viewport overlay and `enter()` returns Err.
        let seed_rt = new_native_runtime();
        let seed_doc = TestDoc::new("seed-scene")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
            .with(|doc| doc.mechanical = Some(default_mech_config("board")))
            .build();
        seed_rt.open_project(seed_doc).unwrap();
        let seed_scope = seed_rt.scope().unwrap();
        let seed_accepted = seed_rt.model().accepted.unwrap();
        let (seed_asm, _) =
            resolved_mechanical_cached(&seed_accepted, &seed_scope).expect("resolved mechanical");
        let displayed_scene = Rc::new(CadScene {
            scope: seed_scope.clone(),
            token: seed_accepted.token,
            snapshot: seed_accepted,
            result: Default::default(),
            prepared: Rc::new(boardstudio_model::model::PreparedCaseAssemblyIR {
                revision: 1,
                bodies: vec![],
            }),
            physical_fingerprint: None,
            mechanical: Some(Rc::new((*seed_asm).clone())),
            fidelity: CaseSceneFidelity::FastPreview,
            contours: Rc::from([]),
        });

        type Bag = (
            PlacementDraftController,
            crate::workspace::CaseWorkspaceState,
            Signal<Option<String>>,
        );
        fn app() -> Element {
            let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
            let scene_ctx = use_context::<Rc<CadScene>>();
            let runtime = use_context::<Rc<Runtime>>();
            let store = use_app_store_test_provider(runtime);
            let workspace = use_signal(|| Workspace::Case);
            use_context_provider(|| WorkspaceState(workspace));
            use_context_provider(|| store.instance_selection);
            let selected = use_signal(|| None);
            let anchor = use_signal(|| None);
            use_context_provider(|| SelectionAdapter::new(selected, anchor));
            let appearance = use_memo(|| "dark");
            use_context_provider(|| ResolvedAppearance(appearance));
            use_test_case_generation_state();
            let selection = CaseSelection {
                layer: use_signal(|| None),
                display: use_signal(std::collections::BTreeMap::new),
            };
            use_context_provider(|| selection);
            let case_state = crate::workspace::use_case_workspace_state();
            let placement = use_placement_draft_controller();
            use_context_provider(|| placement);
            let scope = use_context::<Scope>();
            let drag_msg = use_signal(|| None::<String>);
            *slot.borrow_mut() = Some((placement, case_state, drag_msg));
            let _ = drag_msg;
            rsx! {
                CaseViewportStage {
                    source: CaseViewportSource {
                        scope,
                        displayed_scene: Some(scene_ctx),
                        exact_scene: None,
                        preview: None,
                    },
                    keycaps_preview: None,
                    model_rows: None,
                    selected_layer: String::new(),
                    display: CaseDisplay::default(),
                    selected_reference: None,
                }
            }
        }

        // Runtime with NO accepted project causes placement.enter() to return Err.
        let runtime = new_native_runtime();
        let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(app);
        dom.provide_root_context(runtime);
        dom.provide_root_context(seed_scope);
        dom.provide_root_context(displayed_scene);
        dom.provide_root_context(bag_slot.clone());
        dom.rebuild_to_vec();

        let (placement, case_state, _drag_msg) = *bag_slot.borrow().as_ref().unwrap();
        let mut edit_mode = case_state.edit_mode();
        assert_eq!(edit_mode(), None);

        // Toggling Edit gaskets (0) fails enter() and must reset edit_mode back to None
        // while keeping placement.error() visible even though placement_session is None.
        edit_mode.set(Some(0));
        run_queued_tasks(&mut dom);
        dom.render_immediate_to_vec();
        run_queued_tasks(&mut dom);
        dom.render_immediate_to_vec();

        assert_eq!(
            edit_mode(),
            None,
            "failed enter() must unpress toolbar mode"
        );
        assert!(!placement.is_active());
        let enter_err = placement.error().expect("enter() failure stored error");
        assert!(
            contains_rendered_text(&dom, &enter_err),
            "viewport must render placement.error() even when session is None: {enter_err}"
        );

        // Stale and placement.error() both take priority over any older drag message.
        assert_eq!(
            resolve_placement_priority_message(None, Some(enter_err.clone())),
            Some(enter_err)
        );
    }

    #[test]
    fn failed_mount_drag_surfaces_mount_error_not_gasket_copy() {
        use crate::case_handles::ViewerHandleTarget;
        use crate::shared_viewer::{HandleGesturePhase, Viewport3dQueries};
        use boardstudio_core_mechanical::mechanical::change::MountCollection as Collection;
        use boardstudio_model::model::{
            CaseClosureSpec, ClosureMount, ClosureMountKind, EnclosureArchitecture, GasketCarrier,
            GasketCompressionSpec, GasketStyle, Mount, MountKind, PlateMode,
        };

        let runtime = new_native_runtime();
        let mut mech = default_mech_config("board");
        mech.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.1,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.15,
                min_per_half: 4,
            },
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        // The mount pins a region id that does not exist, so the drag can
        // never snap onto an eligible closure site.
        let mut missing_region = ClosureMount::new(
            ClosureMountKind::Magnet,
            Mount {
                id: "magnet:missing-region:0".into(),
                at: Vec2 { x: 10.0, y: 10.0 },
                kind: MountKind::Hole,
                hole_diameter: 3.2,
                boss_diameter: None,
                height: None,
            },
        );
        missing_region.region_id = Some("missing-region".into());
        mech.closure_mounts = Some(vec![missing_region]);
        let document = TestDoc::new("failed-mount-drag")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
            .with(|doc| doc.mechanical = Some(mech))
            .build();
        runtime.open_project(document).unwrap();
        let scope = runtime.scope().unwrap();
        let accepted = runtime.model().accepted.unwrap();
        let (assembly, _) =
            resolved_mechanical_cached(&accepted, &scope).expect("resolved mechanical");
        let scene = Rc::new(CadScene {
            scope: scope.clone(),
            token: accepted.token,
            snapshot: accepted.clone(),
            result: Default::default(),
            prepared: Rc::new(boardstudio_model::model::PreparedCaseAssemblyIR {
                revision: accepted.document.revision,
                bodies: vec![],
            }),
            physical_fingerprint: None,
            mechanical: Some(Rc::new((*assembly).clone())),
            fidelity: CaseSceneFidelity::Exact,
            contours: Rc::from([]),
        });

        type Bag = (
            PlacementDraftController,
            Signal<TransientView>,
            Signal<Option<String>>,
            Signal<Option<Vec<ViewerHandle>>>,
            CaseSelection,
            Viewport3dControlBridge,
            u64,
        );
        fn app() -> Element {
            let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
            let controller = use_placement_draft_controller();
            let transient = use_signal(TransientView::default);
            let gesture_msg = use_signal(|| None::<String>);
            let handle_preview = use_signal(|| None::<Vec<ViewerHandle>>);
            let selection = CaseSelection {
                layer: use_signal(|| None),
                display: use_signal(std::collections::BTreeMap::new),
            };
            let bridge = Viewport3dControlBridge::default();
            let reg = bridge.register_viewport(Viewport3dQueries {
                dispatch: Rc::new(|_| {}),
                project_points: Rc::new(|_| Vec::new()),
                canvas_css_size: Rc::new(|| (800.0, 600.0)),
                pick_at_client: Rc::new(|_, _| None),
                point_on_plane_at_client: Rc::new(|_, _, _| None),
                camera_pose: Rc::new(|| Some([0.0, 0.0, 40.0, 0.0, 0.0, 1.0, 1.0])),
            });
            *slot.borrow_mut() = Some((
                controller,
                transient,
                gesture_msg,
                handle_preview,
                selection,
                bridge,
                reg,
            ));
            rsx! {}
        }

        let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(app);
        dom.provide_root_context(bag_slot.clone());
        dom.rebuild_to_vec();
        let (controller, transient_sig, gesture_msg, handle_preview, selection, bridge, _reg) =
            bag_slot.borrow().as_ref().unwrap().clone();

        controller
            .enter(
                &runtime,
                &scope,
                1,
                Some(transient_sig),
                Some(&bridge),
                None,
            )
            .unwrap();
        let handles = vec![ViewerHandle {
            id: "case-mount:closure/magnet:missing-region:0".into(),
            x: 10.0,
            y: 10.0,
            z: 1.0,
            tangent_x: 1.0,
            tangent_y: 0.0,
            normal_x: 0.0,
            normal_y: 1.0,
            length: 3.2,
            invalid: false,
            target: ViewerHandleTarget::Mount {
                owner: Collection::Closure,
                mount_id: "magnet:missing-region:0".into(),
            },
        }];
        let gesture = Rc::new(RefCell::new(CaseDrag::default()));
        let identity = ViewerIdentity {
            scope: scope.clone(),
            snapshot_token: accepted.token,
            revision: accepted.document.revision,
            renderer_sequence: 1,
        };
        let make_ctx = || CaseGestureContext {
            scene: &scene,
            identity: &identity,
            settings: None,
            handles: &handles,
            gesture: &gesture,
            preview: handle_preview,
            message: gesture_msg,
            selection,
            runtime: &runtime,
            live_preview: true,
            placement: controller,
        };

        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::Start,
            "case-mount:closure/magnet:missing-region:0",
            Some([10.0, 10.0, 0.0]),
        );
        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::Move,
            "case-mount:closure/magnet:missing-region:0",
            Some([30.0, 20.0, 0.0]),
        );
        let move_msg = gesture_msg().expect("move error message");
        assert!(move_msg.contains("eligible closure site"), "{move_msg}");
        assert!(
            !move_msg.contains("gasket perimeter position"),
            "{move_msg}"
        );

        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::End,
            "case-mount:closure/magnet:missing-region:0",
            Some([30.0, 20.0, 0.0]),
        );
        let end_msg = gesture_msg().expect("end error message");
        assert!(end_msg.contains("eligible closure site"), "{end_msg}");
        assert!(!end_msg.contains("gasket perimeter position"), "{end_msg}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn instant_drag_clears_placement_error_cancels_cleanly_and_commits_once() {
        use crate::case_handles::ViewerHandleTarget;
        use crate::mechanical_settings::use_mechanical_settings;
        use crate::shared_viewer::{HandleGesturePhase, Viewport3dQueries};
        use boardstudio_model::model::EnclosureArchitecture;
        use boardstudio_web_ui_model::{Workspace, store::use_app_store_test_provider};

        // Seed scope for the failed enter (empty runtime has no accepted snapshot).
        let seed_rt = new_native_runtime();
        let seed_doc = TestDoc::new("legacy-seed")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
            .with(|doc| doc.mechanical = Some(default_mech_config("board")))
            .build();
        seed_rt.open_project(seed_doc).unwrap();
        let seed_scope = seed_rt.scope().unwrap();

        let runtime = new_native_runtime();
        let mut mech = default_mech_config("board");
        mech.architecture = EnclosureArchitecture::plate_tab_gasket_default();
        let document = TestDoc::new("legacy-drag-clears-error")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
            .with(|doc| doc.mechanical = Some(mech))
            .build();
        runtime.open_project(document).unwrap();
        let scope = runtime.scope().unwrap();
        let accepted = runtime.model().accepted.unwrap();
        let (assembly, _) =
            resolved_mechanical_cached(&accepted, &scope).expect("resolved mechanical");
        let support_id = assembly
            .gasket_supports
            .first()
            .expect("gasket support")
            .id
            .clone();
        let scene = Rc::new(CadScene {
            scope: scope.clone(),
            token: accepted.token,
            snapshot: accepted.clone(),
            result: Default::default(),
            prepared: Rc::new(boardstudio_model::model::PreparedCaseAssemblyIR {
                revision: accepted.document.revision,
                bodies: vec![],
            }),
            physical_fingerprint: None,
            mechanical: Some(Rc::new((*assembly).clone())),
            fidelity: CaseSceneFidelity::Exact,
            contours: Rc::from([]),
        });

        type Bag = (
            PlacementDraftController,
            MechanicalSettingsState,
            Signal<Option<String>>,
            Signal<Option<Vec<ViewerHandle>>>,
            CaseSelection,
        );
        fn app() -> Element {
            let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
            let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
            use_hook(move || store.workspace.set(Workspace::Case));
            let case_state = crate::workspace::use_case_workspace_state();
            let on_finding = use_callback(|_: String| {});
            let settings = use_mechanical_settings(case_state, on_finding);
            let controller = use_placement_draft_controller();
            let gesture_msg = use_signal(|| None::<String>);
            let handle_preview = use_signal(|| None::<Vec<ViewerHandle>>);
            let selection = CaseSelection {
                layer: use_signal(|| None),
                display: use_signal(std::collections::BTreeMap::new),
            };
            *slot.borrow_mut() =
                Some((controller, settings, gesture_msg, handle_preview, selection));
            rsx! {}
        }
        let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(app);
        dom.provide_root_context(runtime.clone());
        dom.provide_root_context(bag_slot.clone());
        dom.rebuild_to_vec();
        let (controller, settings, gesture_msg, handle_preview, selection) =
            bag_slot.borrow().as_ref().unwrap().clone();

        // Failed enter on the empty seed runtime's counterpart: use a fresh empty runtime.
        let empty_runtime = new_native_runtime();
        let err = controller
            .enter(&empty_runtime, &seed_scope, 1, None, None, None)
            .expect_err("enter without accepted snapshot fails");
        assert_eq!(controller.error().as_deref(), Some(err.as_str()));
        assert_eq!(
            resolve_placement_priority_message(None, controller.error()),
            Some(err.clone())
        );

        let handle_id = format!("gasket-handle:{support_id}");
        let handles = vec![ViewerHandle {
            id: handle_id.clone(),
            x: 10.0,
            y: 10.0,
            z: 1.0,
            tangent_x: 1.0,
            tangent_y: 0.0,
            normal_x: 0.0,
            normal_y: 1.0,
            length: 8.0,
            invalid: false,
            target: ViewerHandleTarget::Gasket {
                support_id: support_id.clone(),
            },
        }];
        let gesture = Rc::new(RefCell::new(CaseDrag::default()));
        let identity = ViewerIdentity {
            scope: scope.clone(),
            snapshot_token: accepted.token,
            revision: accepted.document.revision,
            renderer_sequence: 1,
        };
        let _ = Viewport3dQueries {
            dispatch: Rc::new(|_| {}),
            project_points: Rc::new(|_| Vec::new()),
            canvas_css_size: Rc::new(|| (800.0, 600.0)),
            pick_at_client: Rc::new(|_, _| None),
            point_on_plane_at_client: Rc::new(|_, _, _| None),
            camera_pose: Rc::new(|| Some([0.0, 0.0, 40.0, 0.0, 0.0, 1.0, 1.0])),
        };
        let make_ctx = || CaseGestureContext {
            scene: &scene,
            identity: &identity,
            settings: Some(&settings),
            handles: &handles,
            gesture: &gesture,
            preview: handle_preview,
            message: gesture_msg,
            selection,
            runtime: &runtime,
            live_preview: false,
            placement: controller,
        };
        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::Start,
            &handle_id,
            Some([10.0, 10.0, 0.0]),
        );
        assert!(
            controller.error().is_none(),
            "a new drag must clear stale placement error, got {:?}",
            controller.error()
        );
        assert!(gesture_msg().is_some(), "drag feedback surfaces");
        assert!(!controller.is_active(), "no placement session opens");

        let revision = || runtime.model().accepted.unwrap().document.revision;
        let start_revision = revision();
        let support = &assembly.gasket_supports[0];
        let target = [
            (support.at.x + support.tangent.x * 12.0) as f32,
            (support.at.y + support.tangent.y * 12.0) as f32,
            1.0,
        ];

        // Move reposes the dragged handle from the ephemeral draft; Cancel
        // drops it with zero revisions.
        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::Move,
            &handle_id,
            Some(target),
        );
        let moved = handle_preview().expect("instant drag reposes handles");
        assert!(
            (moved[0].x - handles[0].x).hypot(moved[0].y - handles[0].y) > 1.0,
            "{:?}",
            moved[0]
        );
        handle_case_gesture(make_ctx(), HandleGesturePhase::Cancel, &handle_id, None);
        assert!(handle_preview().is_none());
        assert!(controller.with_instant(|_| ()).is_none());
        assert_eq!(revision(), start_revision);

        // Release commits the drag as exactly one revision.
        for phase in [HandleGesturePhase::Start, HandleGesturePhase::Move] {
            let point = match phase {
                HandleGesturePhase::Start => [support.at.x as f32, support.at.y as f32, 1.0],
                _ => target,
            };
            handle_case_gesture(make_ctx(), phase, &handle_id, Some(point));
        }
        handle_case_gesture(
            make_ctx(),
            HandleGesturePhase::End,
            &handle_id,
            Some(target),
        );
        assert_eq!(revision(), start_revision + 1, "{:?}", gesture_msg());
        assert!(controller.with_instant(|_| ()).is_none());
    }
}
