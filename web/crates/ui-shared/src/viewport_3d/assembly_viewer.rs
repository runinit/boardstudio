//! Shared 3D assembly viewer & focused finding marker mounted by Layout 3D,
//! Keycaps 3D, and Keymap 3D over `<Viewport3D />`.
use crate::case_display::CaseDisplay;
use crate::keyboard::stop_space_pan;
use crate::svg_points::polygon_points;
use crate::ui::{
    alert::{Alert, AlertDescription, AlertVariant},
    button::{Button, ButtonVariant},
    callout::{Callout, CalloutVariant},
    spinner::Spinner,
};
use crate::viewport_3d::{
    ProceduralLayoutSnapshot, ScopedDisplayChange, ScopedViewerSignal, ViewerFocusRequest,
    ViewerSignalKind, Viewport3D, Viewport3dControlBridge, ViewportSource,
    camera::CameraMorphTween,
    geometry::procedural_part_for_pick,
    live_preview::{
        LiveBaseline, LivePreviewResolution, build_live_preview_buffers,
        is_pose_only_board_compatible,
    },
    sources::{use_keycaps_cad_preview, use_layout_preview_source},
};
use boardstudio_application::{AcceptedSnapshot, Scope, SelectionMode, SnapshotToken};
use boardstudio_model::model::{FindingMarker, ProjectDoc, SceneDelta};
use boardstudio_web_runtime::{
    layout_viewer_source::{
        LayoutKeycapPickSource, LayoutPreviewSnapshot, mounted_module_for_pick,
    },
    model_delivery::ModelDeliveryRows,
    runtime::{KeycapsCadPreview, Runtime},
};
use boardstudio_web_ui_model::{
    Workspace,
    finding_navigation::{
        FindingNavigationTarget, FocusedFinding, KeycapsFitState, finding_navigation_target,
        is_current_finding, target_board_id,
    },
    owner::owner_is_current,
    selection::{ContextRequest, SelectionAdapter, submit_context},
    state::ResolvedAppearance,
    tree::{TreeContext, context_for_part},
};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[component]
pub fn FocusedFindingMarker(
    workspace: Workspace,
    scope: Option<Scope>,
    token: Option<SnapshotToken>,
    revision: Option<u64>,
    active_board_id: String,
    finding: Option<FocusedFinding>,
    markers: Rc<[FindingMarker]>,
) -> Element {
    let marker = finding.as_ref().and_then(|f| {
        is_current_finding(
            f,
            workspace,
            scope.as_ref(),
            token,
            revision,
            &active_board_id,
        )
        .then(|| {
            markers
                .iter()
                .find(|m| m.finding_id == f.finding_id && m.board_id == f.scope.board_id)
        })
        .flatten()
    });
    if let Some(marker) = marker {
        rsx! {
            g { class: "wb-outline-finding is-focused", "data-finding-id": "{marker.finding_id}",
                for (i, c) in marker.contours.iter().enumerate() {
                    polygon { key: "focused-finding-contour-{i}", points: polygon_points(&c.points) }
                }
            }
        }
    } else {
        rsx! {}
    }
}

fn keycap_status(
    blocker: Option<String>,
    pending: bool,
    error: Option<String>,
    on_retry: EventHandler,
) -> Element {
    rsx! {
        if let Some(blocker) = blocker {
            div { role: "status", class: "m-0 px-3 py-2", Callout { variant: CalloutVariant::Warning, "{blocker}" } }
        } else if pending {
            div { role: "status", class: "m-0 px-3 py-2",
                Callout { variant: CalloutVariant::Info, Spinner {} "Generating keycap CAD…" }
            }
        }
        if let Some(error) = error {
            Alert { class: "m-0 px-3 py-2", variant: AlertVariant::Destructive,
                AlertDescription { "Keycap preview failed: {error}" }
            }
            Button {
                variant: ButtonVariant::Secondary,
                button_type: "button",
                onkeydown: stop_space_pan,
                onclick: move |_| on_retry.call(()),
                "Retry keycaps"
            }
        }
    }
}

/// The procedural first-frame source for the accepted snapshot, reused while
/// `(scope, token, revision)` and the accepted document/scene are unchanged.
/// `Viewport3D` keys its projection cache on the source's address, so a fresh
/// `Rc` per render would re-project, resubmit and bump `camera_revision` forever.
fn cached_procedural_snapshot(
    cache: &RefCell<Option<Rc<ProceduralLayoutSnapshot>>>,
    scope: Scope,
    accepted: &AcceptedSnapshot,
    resolved_document: &std::sync::Arc<boardstudio_model::model::ProjectDoc>,
    scene: &std::sync::Arc<boardstudio_model::model::SceneDelta>,
    transient_preview: bool,
) -> Option<Rc<ProceduralLayoutSnapshot>> {
    if let Some(cached) = cache.borrow().as_ref().filter(|cached| {
        cached.scope == scope
            && cached.snapshot_token == accepted.token
            && cached.revision == accepted.document.revision
            && cached.transient_preview == transient_preview
            && std::sync::Arc::ptr_eq(&cached.document, resolved_document)
            && std::sync::Arc::ptr_eq(&cached.scene, scene)
    }) {
        return Some(cached.clone());
    }
    let board = resolved_document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id)?;
    let contours = scene
        .board_contours
        .iter()
        .find(|entry| entry.board_id == scope.board_id)
        .map(|entry| entry.contours.clone())
        .unwrap_or_default();
    let snapshot = Rc::new(ProceduralLayoutSnapshot {
        thickness: board.thickness,
        scope,
        snapshot_token: accepted.token,
        revision: accepted.document.revision,
        document: resolved_document.clone(),
        scene: scene.clone(),
        contours,
        transient_preview,
    });
    *cache.borrow_mut() = Some(snapshot.clone());
    Some(snapshot)
}

/// The store's memoized resolved document for `accepted`; without a store (standalone
/// examples) resolve once, sharing `accepted.document` when it has no mirrored halves.
fn resolved_document_for(
    store: Option<boardstudio_web_ui_model::AppStore>,
    accepted: &AcceptedSnapshot,
) -> std::sync::Arc<boardstudio_model::model::ProjectDoc> {
    if let Some(store) = store {
        return store.resolved_document_or(accepted);
    }
    match boardstudio_application::resolved_document(&accepted.document) {
        std::borrow::Cow::Borrowed(_) => accepted.document.clone(),
        std::borrow::Cow::Owned(document) => std::sync::Arc::new(document),
    }
}

#[derive(Clone)]
pub(super) struct RetainedCanonicalScene {
    pub(super) preview: Rc<LayoutPreviewSnapshot>,
    pub(super) model_rows: Option<ModelDeliveryRows>,
    pub(super) keycaps: Option<Rc<KeycapsCadPreview>>,
}

thread_local! {
    // The warm projection cache clears this slot with the parked canvas at scope changes.
    static WARM_CANONICAL: Rc<RefCell<Option<RetainedCanonicalScene>>> = Rc::default();
}

pub(super) fn warm_canonical() -> Rc<RefCell<Option<RetainedCanonicalScene>>> {
    WARM_CANONICAL.with(Clone::clone)
}

impl RetainedCanonicalScene {
    fn baseline(&self) -> LiveBaseline<'_> {
        let preview = &self.preview;
        LiveBaseline {
            document: &preview.resolved_document,
            transforms: &preview.transforms,
            module_scenes: &preview.module_scenes,
            contours: &preview.contours,
            models: &preview.preview.models,
            model_parts: &preview.model_parts,
            delivered_parts: super::host::layout_delivered_parts(preview, self.model_rows.as_ref()),
            board_reference: preview.board_reference.as_ref().filter(|r| r.enabled),
            keycap_body_ids: self
                .keycaps
                .iter()
                .flat_map(|preview| &preview.bodies)
                .map(|body| body.id.as_str())
                .collect(),
        }
    }
}

struct LivePreviewCache {
    baseline: Rc<LayoutPreviewSnapshot>,
    target: Arc<SceneDelta>,
    keycaps_generation: Option<u64>,
    resolution: LivePreviewResolution,
}

fn retained_pick_part(document: &ProjectDoc, board_id: &str, reference: &str) -> Option<String> {
    let id = reference
        .strip_prefix("keycap:")
        .or_else(|| reference.strip_prefix("keycap-legend:"))
        .unwrap_or(reference);
    procedural_part_for_pick(document, board_id, id)
}

/// Renderer object IDs that show a selected Part: its housing or delivered model
/// (Layout names delivered models after their exact Part, so mirrored halves that
/// share a `reference` highlight independently) and its keycap and legend.
fn selection_highlight_ids(part_ids: &[String]) -> Vec<String> {
    part_ids
        .iter()
        .flat_map(|id| {
            [
                id.clone(),
                format!("keycap:{id}"),
                format!("keycap-legend:{id}"),
                format!("{}{id}", super::geometry::PROCEDURAL_KEYCAP_PREFIX),
                format!("{}{id}", super::geometry::PROCEDURAL_LEGEND_PREFIX),
            ]
        })
        .collect()
}

/// Payload for a 3D assembly stage click forwarded before default selection:
/// `(picked_reference, client_x, client_y, modifiers)`.
pub type AssemblyClientPick = (Option<String>, f64, f64, Modifiers);

#[component]
pub fn AssemblyViewer3d(
    #[props(default)] keycaps_fit: Option<KeycapsFitState>,
    #[props(default)] focused_finding: Option<FocusedFinding>,
    #[props(default)] on_mounted_module_pick: Option<EventHandler<String>>,
    #[props(default)] on_pick_at_client: Option<EventHandler<AssemblyClientPick>>,
    #[props(default)] on_empty_click: Option<EventHandler<()>>,
    #[props(default)] overlay: Option<Element>,
    #[props(default)] bridge: Option<Viewport3dControlBridge>,
    #[props(default)] morph_tween: Option<CameraMorphTween>,
    #[props(default)] on_morph_settled: Option<EventHandler<u64>>,
    #[props(default)] on_first_frame: Option<EventHandler<u64>>,
) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let store = boardstudio_web_ui_model::try_use_app_store();
    if let Some(store) = store {
        let _ = store.selection.read();
        let _ = store.display_preview.read();
    }
    let selection = use_context::<SelectionAdapter>();
    let theme = use_context::<ResolvedAppearance>().0;

    let model = runtime.model();
    let live_display_preview = model.display_preview.as_ref();
    let (canonical_preview, has_request) = use_layout_preview_source(
        runtime.clone(),
        morph_tween.is_some() || live_display_preview.is_some(),
    );
    let procedural_cache = use_hook(|| Rc::new(RefCell::new(None::<Rc<ProceduralLayoutSnapshot>>)));
    let retained_canonical = use_hook(warm_canonical);
    let live_cache = use_hook(|| Rc::new(RefCell::new(None::<LivePreviewCache>)));
    let current = runtime.scope().zip(model.accepted.as_ref());
    let keycaps_input = keycaps_fit
        .as_ref()
        .and_then(KeycapsFitState::current_preview_input)
        .filter(|input| {
            current.as_ref().is_some_and(|(scope, accepted)| {
                input.scope == *scope
                    && input.token == accepted.token
                    && input.revision == accepted.document.revision
            })
        });
    let keycaps = use_keycaps_cad_preview(runtime.clone(), keycaps_input.clone());
    let preview_error = runtime.layout_preview_error();
    let resolved = current.as_ref().map(|(_, accepted)| {
        canonical_preview.as_ref().map_or_else(
            || resolved_document_for(store, accepted),
            |preview| preview.resolved_document.clone(),
        )
    });
    let mut canonical = None;
    let mut retained_for = None;
    let mut live_preview = None;

    if let Some(((scope, accepted), resolved)) = current.as_ref().zip(resolved.as_ref()) {
        let mut retained = retained_canonical.borrow_mut();
        if preview_error.is_some()
            || retained.as_ref().is_some_and(|base| {
                let preview = &base.preview;
                &preview.owner.scope != scope
                    || (preview.owner.snapshot_token != accepted.token
                        && !is_pose_only_board_compatible(
                            &preview.resolved_document,
                            resolved,
                            &preview.module_scenes,
                            &accepted.scene.module_scenes,
                            &scope.board_id,
                        ))
            })
        {
            retained.take();
            live_cache.borrow_mut().take();
        }
        if let Some(preview) = canonical_preview {
            let model_rows = runtime.layout_model_delivery(&preview);
            let keycaps_preview = keycaps.preview.as_ref().filter(|caps| {
                keycaps_input.as_ref().is_some_and(|input| {
                    caps.scope == input.scope
                        && caps.token == input.token
                        && caps.revision == input.revision
                        && caps.specs == input.specs
                })
            });
            // A stale fit can have no CAD input while its new snapshot is being
            // assessed. Keep the retained CAD bodies through that interval.
            let awaiting_fit = retained.as_ref().is_some_and(|base| base.keycaps.is_some())
                && keycaps_fit.as_ref().is_some_and(|fit| {
                    fit.refreshing
                        || fit.source.scope != *scope
                        || fit.source.token != accepted.token
                        || fit.source.revision != accepted.document.revision
                });
            let canonical_ready = preview_error.is_none()
                && model_rows.is_some()
                && ((keycaps_input.is_none() && !awaiting_fit)
                    || keycaps_preview.is_some()
                    || keycaps.error.is_some());
            // A prepare already in flight may finish during the next drag. Keep
            // the uploaded scene and its model/keycap rows for the whole gesture.
            if canonical_ready && live_display_preview.is_none() {
                *retained = Some(RetainedCanonicalScene {
                    preview,
                    model_rows,
                    keycaps: keycaps_preview.cloned(),
                });
                live_cache.borrow_mut().take();
            }
        }

        if let Some(base) = retained.as_ref() {
            let preview = &base.preview;
            let lease_current = preview.owner.snapshot_token == accepted.token
                && preview.lease.matches(&preview.owner);
            if !lease_current {
                retained_for = Some((scope.clone(), accepted.token, accepted.document.revision));
            }
            if !lease_current || live_display_preview.is_some() {
                let target = live_display_preview.unwrap_or(&accepted.scene);
                let keycaps_generation = base.keycaps.as_ref().map(|caps| caps.generation);
                let mut cache = live_cache.borrow_mut();
                cache.take_if(|entry| {
                    !Rc::ptr_eq(&entry.baseline, preview)
                        || !Arc::ptr_eq(&entry.target, target)
                        || entry.keycaps_generation != keycaps_generation
                });
                let frame = cache.get_or_insert_with(|| LivePreviewCache {
                    baseline: preview.clone(),
                    target: target.clone(),
                    keycaps_generation,
                    resolution: build_live_preview_buffers(
                        &base.baseline(),
                        resolved,
                        target,
                        &scope.board_id,
                    ),
                });
                match &frame.resolution {
                    LivePreviewResolution::NoChange => canonical = Some(base.clone()),
                    LivePreviewResolution::Overrides(buffers) => {
                        live_preview = Some(buffers.clone());
                        canonical = Some(base.clone());
                    }
                    LivePreviewResolution::FallbackToProcedural => {
                        if live_display_preview.is_none() {
                            retained.take();
                        }
                    }
                }
            } else {
                canonical = Some(base.clone());
            }
        }
    } else {
        retained_canonical.borrow_mut().take();
        live_cache.borrow_mut().take();
    }

    let (preview, model_rows, keycaps_preview) = canonical.map_or((None, None, None), |base| {
        (Some(base.preview), base.model_rows, base.keycaps)
    });
    let rendered_keycaps_generation = keycaps_preview.as_ref().map(|preview| preview.generation);
    let procedural_fallback = if preview.is_none() {
        current
            .as_ref()
            .zip(resolved.as_ref())
            .and_then(|((scope, accepted), resolved)| {
                cached_procedural_snapshot(
                    &procedural_cache,
                    scope.clone(),
                    accepted,
                    resolved,
                    live_display_preview.unwrap_or(&accepted.scene),
                    live_display_preview.is_some(),
                )
            })
    } else {
        None
    };
    let source = preview
        .as_ref()
        .map(|preview| ViewportSource::Layout(preview.clone(), retained_for.clone()))
        .or_else(|| {
            procedural_fallback
                .clone()
                .map(ViewportSource::ProceduralLayout)
        });
    let retained = retained_for.is_some() && preview.is_some();
    let mut display = use_signal(CaseDisplay::default);
    let on_signal = {
        let runtime = runtime.clone();
        let selection = selection.clone();
        let preview = preview.clone();
        let procedural_fallback = procedural_fallback.clone();
        let source = source.clone();
        let keycaps_preview = keycaps_preview.clone();
        move |event: ScopedViewerSignal| {
            if !event.is_current()
                || !source
                    .as_ref()
                    .is_some_and(|source| source.is_current(&runtime))
            {
                return;
            }
            if let Some(preview) = preview.as_ref() {
                if !owner_is_current(
                    &preview.owner.scope,
                    preview.owner.snapshot_token,
                    &event.identity.scope,
                    event.identity.snapshot_token,
                ) {
                    return;
                }
            } else if let Some(procedural) = procedural_fallback.as_ref() {
                if !owner_is_current(
                    &procedural.scope,
                    procedural.snapshot_token,
                    &event.identity.scope,
                    event.identity.snapshot_token,
                ) {
                    return;
                }
            } else {
                return;
            }
            let event_scope = event.identity.scope.clone();
            let resolve_part_id = |accepted: &boardstudio_application::AcceptedSnapshot,
                                   reference: &str|
             -> Option<String> {
                if retained {
                    let resolved = resolved_document_for(store, accepted);
                    return retained_pick_part(&resolved, &event_scope.board_id, reference);
                }
                let Some(preview) = preview.as_ref() else {
                    let resolved = procedural_fallback.as_ref().map_or_else(
                        || resolved_document_for(store, accepted),
                        |procedural| procedural.document.clone(),
                    );
                    return procedural_part_for_pick(&resolved, &event_scope.board_id, reference);
                };
                let body_ids = keycaps_preview
                    .as_ref()
                    .map(|keycaps| {
                        keycaps
                            .bodies
                            .iter()
                            .map(|body| body.id.clone())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let pick_source = keycaps_preview
                    .as_ref()
                    .zip(rendered_keycaps_generation)
                    .map(|(keycaps, rendered_generation)| LayoutKeycapPickSource {
                        scope: &keycaps.scope,
                        snapshot_token: keycaps.token,
                        revision: keycaps.revision,
                        generation: keycaps.generation,
                        rendered_generation,
                        specs: &keycaps.specs,
                        body_ids: &body_ids,
                    });
                preview
                    .part_for_current_pick(
                        accepted,
                        &preview.owner.scope,
                        preview.owner.source_generation,
                        reference,
                        pick_source.as_ref(),
                    )
                    .or_else(|| {
                        procedural_part_for_pick(
                            &preview.resolved_document,
                            &event_scope.board_id,
                            reference,
                        )
                    })
            };
            match event.kind {
                ViewerSignalKind::StageClicked {
                    reference,
                    client_x,
                    client_y,
                    modifiers,
                } => {
                    let Some(on_client_pick) = on_pick_at_client else {
                        return;
                    };
                    let model = runtime.model();
                    if model.active_board_id != event_scope.board_id
                        || model.active_instance_id != event_scope.instance_id
                    {
                        return;
                    }
                    let reference = if retained {
                        model
                            .accepted
                            .as_ref()
                            .and_then(|accepted| {
                                reference
                                    .as_deref()
                                    .and_then(|id| resolve_part_id(accepted, id))
                            })
                            .or(reference)
                    } else {
                        reference
                    };
                    on_client_pick.call((reference, client_x, client_y, modifiers));
                }
                ViewerSignalKind::Picked(reference) => {
                    if on_pick_at_client.is_some() {
                        return;
                    }
                    let model = runtime.model();
                    if model.active_board_id != event_scope.board_id
                        || model.active_instance_id != event_scope.instance_id
                    {
                        return;
                    }
                    let Some(accepted) = model.accepted.as_ref() else {
                        return;
                    };
                    let submit = |context: TreeContext| {
                        submit_context(
                            &runtime,
                            &selection,
                            ContextRequest {
                                scope: event_scope.clone(),
                                context,
                                mode: SelectionMode::Replace,
                            },
                        );
                    };
                    if let Some(preview) = preview.as_ref()
                        && let Some(module_id) = if retained {
                            mounted_module_for_pick(
                                &resolved_document_for(store, accepted),
                                &preview.module_scenes,
                                &event_scope.board_id,
                                &reference,
                            )
                        } else {
                            preview.module_for_current_pick(
                                accepted,
                                &preview.owner.scope,
                                preview.owner.source_generation,
                                &reference,
                            )
                        }
                    {
                        if let Some(on_pick) = on_mounted_module_pick {
                            on_pick.call(module_id);
                        } else {
                            submit(TreeContext::MountedModule {
                                board_id: preview.owner.scope.board_id.clone(),
                                module_id,
                            });
                        }
                        return;
                    }
                    let Some(part_id) = resolve_part_id(accepted, &reference) else {
                        if let Some(on_empty) = on_empty_click {
                            on_empty.call(());
                        }
                        return;
                    };
                    let Some(context) = context_for_part(&model, &part_id) else {
                        return;
                    };
                    submit(context);
                }
                ViewerSignalKind::EmptyClicked => {
                    if on_pick_at_client.is_some() {
                        return;
                    }
                    if let Some(on_empty) = on_empty_click {
                        on_empty.call(());
                    }
                }
                ViewerSignalKind::Failed(message) => runtime.report(message),
                _ => {}
            }
        }
    };
    let on_display_change = {
        let preview = preview.clone();
        let procedural_fallback = procedural_fallback.clone();
        let source = source.clone();
        let runtime = runtime.clone();
        move |event: ScopedDisplayChange| {
            let current = |scope: &Scope, token: SnapshotToken| {
                owner_is_current(
                    scope,
                    token,
                    &event.identity.scope,
                    event.identity.snapshot_token,
                )
            };
            let matches_source = match (preview.as_ref(), procedural_fallback.as_ref()) {
                (Some(preview), _) => {
                    current(&preview.owner.scope, preview.owner.snapshot_token)
                        && (retained || preview.lease.matches(&preview.owner))
                }
                (None, Some(procedural)) => current(&procedural.scope, procedural.snapshot_token),
                (None, None) => false,
            };
            if event.is_current()
                && matches_source
                && source
                    .as_ref()
                    .is_some_and(|source| source.is_current(&runtime))
            {
                display.set(event.display);
            }
        }
    };

    let keycap_status = keycap_status(
        keycaps_fit
            .as_ref()
            .and_then(|fit| fit.preview_blocker_message()),
        keycaps.pending,
        keycaps.error.clone(),
        keycaps.retry,
    );
    // Report canonical preview failures alongside the procedural placeholder.
    let error_banner = preview_error.as_ref().map(|error| {
        rsx! {
            Alert { class: "m-0 px-3 py-2", variant: AlertVariant::Destructive,
                AlertDescription { "3D preview unavailable: {error}" }
            }
        }
    });
    let source = match source {
        Some(source) => source,
        None => {
            return rsx! {
                div { class: "viewport-3d-host",
                    div { class: "viewport-3d-banners",
                        if let Some(banner) = error_banner {
                            {banner}
                        } else {
                            div { role: "status", class: "m-0 px-3 py-2",
                                Callout { variant: CalloutVariant::Info,
                                    if runtime.layout_preview_pending() || has_request { Spinner {} }
                                    if has_request {
                                        "Preparing canonical board preview…"
                                    } else {
                                        "Open a project and select a board to view its assembly."
                                    }
                                }
                            }
                        }
                        {keycap_status}
                    }
                }
            };
        }
    };

    let focus_request = focused_finding.as_ref().and_then(|focused| {
        let preview = preview.as_ref()?;
        let accepted = runtime.model().accepted?;
        let current_preview = runtime.layout_preview()?;
        if focused.scope != preview.owner.scope
            || focused.scope != current_preview.owner.scope
            || focused.token != preview.owner.snapshot_token
            || focused.token != accepted.token
            || focused.revision != preview.document.revision
            || focused.revision != accepted.document.revision
            || !preview.lease.matches(&preview.owner)
            || !current_preview.lease.matches(&current_preview.owner)
            || !Rc::ptr_eq(&current_preview.lease, &preview.lease)
        {
            return None;
        }
        let finding = accepted
            .scene
            .findings
            .iter()
            .find(|finding| finding.id == focused.finding_id)?;
        let target = finding_navigation_target(finding, &accepted.document)?;
        if target_board_id(&target) != focused.scope.board_id {
            return None;
        }
        let target_ids = match target {
            FindingNavigationTarget::Outline { .. } => vec!["pcb-selection".to_owned()],
            FindingNavigationTarget::Board { .. } => vec!["pcb".to_owned()],
            _ if !finding.target_ids.is_empty() => finding.target_ids.clone(),
            _ => return None,
        };
        Some(ViewerFocusRequest {
            scope: focused.scope.clone(),
            snapshot_token: focused.token,
            revision: focused.revision,
            navigation_id: focused.navigation_id,
            target_ids,
        })
    });

    // Highlight selected parts through the renderer's transient `selectedIds`
    // without yanking the camera (unlike `focus_objects`). The saved `CaseDisplay`
    // is never touched, so layer toggles and color picks cannot persist it.
    let selected_ids = selection_highlight_ids(&runtime.model().selected_part_ids);

    // One template for the procedural and canonical sources: the upgrade only
    // changes props, so the same `MountedCanvas` (and WebGL2 context) keeps its
    // camera via `keepCamera` instead of remounting and snapping to `fit()`.
    rsx! {
        div { class: "viewport-3d-host",
            div { class: "viewport-3d-banners",
                {error_banner}
                {keycap_status}
            }
            Viewport3D {
                source,
                keycaps_preview,
                model_rows,
                selected_layer: String::new(),
                live_preview,
                display: display(),
                selected_ids,
                resolved_theme: theme,
                on_signal,
                on_display_change,
                focus_request,
                // Every caller drives the 3D controls from its unified stage toolbar.
                hide_inline_toolbar: true,
                bridge,
                overlay,
                morph_tween,
                on_morph_settled,
                on_first_frame,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::{SessionEpoch, SnapshotToken};
    use boardstudio_web_runtime::test_support::{TestDoc, empty_scene};
    use std::sync::Arc;

    #[test]
    fn procedural_source_keeps_its_address_until_the_accepted_snapshot_changes() {
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "proc".into(),
            board_id: "board-1".into(),
            instance_id: None,
        };
        let accepted = AcceptedSnapshot {
            token: SnapshotToken(4),
            session_epoch: SessionEpoch(1),
            document: Arc::new(
                TestDoc::new("proc")
                    .board("board-1", &["sw1"])
                    .part("sw1", 0.0, 0.0)
                    .build(),
            ),
            scene: empty_scene(1),
        };
        let cache = RefCell::new(None);
        let first = cached_procedural_snapshot(
            &cache,
            scope.clone(),
            &accepted,
            &accepted.document,
            &accepted.scene,
            false,
        )
        .unwrap();
        let again = cached_procedural_snapshot(
            &cache,
            scope.clone(),
            &accepted,
            &accepted.document,
            &accepted.scene,
            false,
        )
        .unwrap();
        assert!(
            Rc::ptr_eq(&first, &again),
            "re-renders reuse one projection source"
        );

        let edited = AcceptedSnapshot {
            token: SnapshotToken(5),
            scene: empty_scene(2),
            ..accepted.clone()
        };
        let next = cached_procedural_snapshot(
            &cache,
            scope.clone(),
            &edited,
            &edited.document,
            &edited.scene,
            false,
        )
        .unwrap();
        assert!(!Rc::ptr_eq(&first, &next));
        assert_eq!(next.snapshot_token, SnapshotToken(5));

        let live_drag = empty_scene(3);
        let dragging = cached_procedural_snapshot(
            &cache,
            scope.clone(),
            &edited,
            &edited.document,
            &live_drag,
            true,
        )
        .unwrap();
        assert!(!Rc::ptr_eq(&next, &dragging));
        assert!(dragging.transient_preview);

        let other_board = Scope {
            board_id: "missing".into(),
            ..scope
        };
        assert!(
            cached_procedural_snapshot(
                &cache,
                other_board,
                &edited,
                &edited.document,
                &edited.scene,
                false,
            )
            .is_none()
        );
    }
}
