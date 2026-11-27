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
    sources::{use_keycaps_cad_preview, use_layout_preview_source},
};
use boardstudio_application::{Scope, SelectionMode, SnapshotToken};
use boardstudio_model::model::FindingMarker;
use boardstudio_web_runtime::layout_viewer_source::LayoutKeycapPickSource;
use boardstudio_web_runtime::runtime::Runtime;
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
use std::rc::Rc;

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
            div { role: "status", class: "m-0 px-3 py-2 first:pt-28", Callout { variant: CalloutVariant::Warning, "{blocker}" } }
        } else if pending {
            div { role: "status", class: "m-0 px-3 py-2 first:pt-28",
                Callout { variant: CalloutVariant::Info, Spinner {} "Generating keycap CAD…" }
            }
        }
        if let Some(error) = error {
            Alert { class: "m-0 px-3 py-2 first:pt-28", variant: AlertVariant::Destructive,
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

/// Payload for a 3D assembly stage click forwarded before default selection:
/// `(picked_reference, client_x, client_y, modifiers)`.
pub type AssemblyClientPick = (Option<String>, f64, f64, Modifiers);

#[component]
pub fn AssemblyViewer3d(
    #[props(default)] keycaps_fit: Option<KeycapsFitState>,
    #[props(default)] focused_finding: Option<FocusedFinding>,
    #[props(default)] on_mounted_module_pick: Option<EventHandler<String>>,
    #[props(default)] on_part_pick: Option<EventHandler<String>>,
    #[props(default)] on_part_hover: Option<EventHandler<Option<String>>>,
    #[props(default)] on_pick_at_client: Option<EventHandler<AssemblyClientPick>>,
    #[props(default)] on_empty_click: Option<EventHandler<()>>,
    #[props(default)] overlay: Option<Element>,
    #[props(default)] hide_inline_toolbar: bool,
    #[props(default)] bridge: Option<Viewport3dControlBridge>,
    #[props(default)] morph_tween: Option<CameraMorphTween>,
    #[props(default)] on_morph_settled: Option<EventHandler<u64>>,
    #[props(default)] on_first_frame: Option<EventHandler<u64>>,
) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let selection = use_context::<SelectionAdapter>();
    let theme = use_context::<ResolvedAppearance>().0;

    let (preview, has_request) = use_layout_preview_source(runtime.clone());
    let keycaps = use_keycaps_cad_preview(
        runtime.clone(),
        keycaps_fit
            .as_ref()
            .and_then(KeycapsFitState::current_preview_input),
    );
    let keycaps_preview = keycaps.preview.clone();
    let rendered_keycaps_generation = keycaps_preview.as_ref().map(|preview| preview.generation);

    let model_rows = preview
        .as_ref()
        .and_then(|preview| runtime.layout_model_delivery(preview));
    let procedural_fallback = if preview.is_none() {
        let model = runtime.model();
        runtime
            .scope()
            .zip(model.accepted.as_ref())
            .and_then(|(scope, accepted)| {
                let board = accepted
                    .document
                    .boards
                    .iter()
                    .find(|board| board.id == scope.board_id)?;
                let contours = accepted
                    .scene
                    .board_contours
                    .iter()
                    .find(|entry| entry.board_id == scope.board_id)
                    .map(|entry| entry.contours.clone())
                    .unwrap_or_default();
                Some(Rc::new(ProceduralLayoutSnapshot {
                    scope,
                    snapshot_token: accepted.token,
                    revision: accepted.document.revision,
                    document: accepted.document.clone(),
                    scene: accepted.scene.clone(),
                    contours,
                    thickness: board.thickness,
                }))
            })
    } else {
        None
    };
    let mut display = use_signal(CaseDisplay::default);
    let on_signal = {
        let runtime = runtime.clone();
        let selection = selection.clone();
        let preview = preview.clone();
        let procedural_fallback = procedural_fallback.clone();
        move |event: ScopedViewerSignal| {
            if !event.is_current() {
                return;
            }
            if let Some(preview) = preview.as_ref() {
                let Some(current) = runtime.layout_preview() else {
                    return;
                };
                if current.owner != preview.owner
                    || !Rc::ptr_eq(&current.lease, &preview.lease)
                    || !owner_is_current(
                        &preview.owner.scope,
                        preview.owner.snapshot_token,
                        &event.identity.scope,
                        event.identity.snapshot_token,
                    )
                {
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
                let Some(preview) = preview.as_ref() else {
                    let board = accepted
                        .document
                        .boards
                        .iter()
                        .find(|board| board.id == event_scope.board_id)?;
                    return accepted
                        .document
                        .parts
                        .iter()
                        .find(|part| part.id == reference && board.part_ids.contains(&part.id))
                        .map(|part| part.id.clone());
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
                preview.part_for_current_pick(
                    accepted,
                    &preview.owner.scope,
                    preview.owner.source_generation,
                    reference,
                    pick_source.as_ref(),
                )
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
                        && let Some(module_id) = preview.module_for_current_pick(
                            accepted,
                            &preview.owner.scope,
                            preview.owner.source_generation,
                            &reference,
                        )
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
                    if let Some(on_pick) = on_part_pick {
                        on_pick.call(part_id);
                        return;
                    }
                    let Some(context) = context_for_part(&model, &part_id) else {
                        return;
                    };
                    submit(context);
                }
                ViewerSignalKind::Hovered(reference) => {
                    let Some(on_hover) = on_part_hover else {
                        return;
                    };
                    let model = runtime.model();
                    if model.active_board_id != event_scope.board_id
                        || model.active_instance_id != event_scope.instance_id
                    {
                        on_hover.call(None);
                        return;
                    }
                    let part_id = reference.as_deref().and_then(|reference| {
                        let accepted = model.accepted.as_ref()?;
                        resolve_part_id(accepted, reference)
                    });
                    on_hover.call(part_id);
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
        move |event: ScopedDisplayChange| {
            if event.is_current()
                && preview.as_ref().is_some_and(|preview| {
                    owner_is_current(
                        &preview.owner.scope,
                        preview.owner.snapshot_token,
                        &event.identity.scope,
                        event.identity.snapshot_token,
                    ) && preview.lease.matches(&preview.owner)
                })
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
    let Some(preview) = preview else {
        if let Some(procedural) = procedural_fallback {
            return rsx! {
                div { class: "viewport-3d-host",
                    {keycap_status}
                    Viewport3D {
                        source: ViewportSource::ProceduralLayout(procedural),
                        keycaps_preview: None,
                        model_rows: None,
                        display: display(),
                        resolved_theme: theme,
                        on_signal,
                        on_display_change,
                        focus_request: None,
                        hide_inline_toolbar,
                        enable_hover: on_part_hover.is_some(),
                        bridge,
                        overlay,
                        morph_tween,
                        on_morph_settled,
                        on_first_frame,
                    }
                }
            };
        }
        let preview_error = runtime.layout_preview_error();
        let message = if let Some(error) = preview_error.as_ref() {
            format!("3D preview unavailable: {error}")
        } else if !has_request {
            "Open a project and select a board to view its assembly.".to_owned()
        } else {
            "Preparing canonical board preview…".to_owned()
        };
        return rsx! {
            div {
                if preview_error.is_some() {
                    Alert { class: "m-0 px-3 py-2 first:pt-28", variant: AlertVariant::Destructive,
                        AlertDescription { "{message}" }
                    }
                } else {
                    div { role: "status", class: "m-0 px-3 py-2 first:pt-28",
                        Callout { variant: CalloutVariant::Info,
                            if runtime.layout_preview_pending() || has_request { Spinner {} }
                            "{message}"
                        }
                    }
                }
                {keycap_status}
            }
        };
    };

    let focus_request = focused_finding.as_ref().and_then(|focused| {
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

    rsx! {
        div { class: "viewport-3d-host",
            {keycap_status}
            Viewport3D {
                source: ViewportSource::Layout(preview),
                keycaps_preview: keycaps.preview,
                model_rows,
                display: display(),
                resolved_theme: theme,
                on_signal,
                on_display_change,
                focus_request,
                hide_inline_toolbar,
                enable_hover: on_part_hover.is_some(),
                bridge,
                overlay,
                morph_tween,
                on_morph_settled,
                on_first_frame,
            }
        }
    }
}
