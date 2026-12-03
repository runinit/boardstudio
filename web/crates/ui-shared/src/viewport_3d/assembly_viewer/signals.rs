use super::super::{
    ProceduralLayoutSnapshot, ScopedDisplayChange, ScopedViewerSignal, ViewerSignalKind,
    ViewportSource, geometry::procedural_part_for_pick,
};
use super::scene::{resolved_document_for, retained_pick_part};
use crate::case_display::CaseDisplay;
use boardstudio_application::{AcceptedSnapshot, Scope, SelectionMode, SnapshotToken};
use boardstudio_web_runtime::{
    layout_viewer_source::{
        LayoutKeycapPickSource, LayoutPreviewSnapshot, mounted_module_for_pick,
    },
    runtime::{KeycapsCadPreview, Runtime},
};
use boardstudio_web_ui_model::{
    AppStore,
    owner::owner_is_current,
    selection::{ContextRequest, SelectionAdapter, submit_context},
    tree::{TreeContext, context_for_part},
};
use dioxus::prelude::*;
use std::rc::Rc;

/// Payload for a 3D assembly stage click forwarded before default selection:
/// `(picked_reference, client_x, client_y, modifiers)`.
pub type AssemblyClientPick = (Option<String>, f64, f64, Modifiers);

#[derive(Clone)]
pub(super) struct AssemblySignalContext {
    pub(super) runtime: Rc<Runtime>,
    pub(super) store: Option<AppStore>,
    pub(super) selection: SelectionAdapter,
    pub(super) preview: Option<Rc<LayoutPreviewSnapshot>>,
    pub(super) procedural_fallback: Option<Rc<ProceduralLayoutSnapshot>>,
    pub(super) source: Option<ViewportSource>,
    pub(super) keycaps_preview: Option<Rc<KeycapsCadPreview>>,
    pub(super) rendered_keycaps_generation: Option<u64>,
    pub(super) retained: bool,
    pub(super) on_mounted_module_pick: Option<EventHandler<String>>,
    pub(super) on_pick_at_client: Option<EventHandler<AssemblyClientPick>>,
    pub(super) on_empty_click: Option<EventHandler<()>>,
}

#[derive(Clone)]
pub(super) struct AssemblyDisplayContext {
    pub(super) runtime: Rc<Runtime>,
    pub(super) preview: Option<Rc<LayoutPreviewSnapshot>>,
    pub(super) procedural_fallback: Option<Rc<ProceduralLayoutSnapshot>>,
    pub(super) source: Option<ViewportSource>,
    pub(super) retained: bool,
    pub(super) display: Signal<CaseDisplay>,
}

fn resolve_pick_part_id(
    ctx: &AssemblySignalContext,
    accepted: &AcceptedSnapshot,
    board_id: &str,
    reference: &str,
) -> Option<String> {
    if ctx.retained {
        let resolved = resolved_document_for(ctx.store, accepted);
        return retained_pick_part(&resolved, board_id, reference);
    }
    let Some(preview) = ctx.preview.as_ref() else {
        let resolved = ctx.procedural_fallback.as_ref().map_or_else(
            || resolved_document_for(ctx.store, accepted),
            |procedural| procedural.document.clone(),
        );
        return procedural_part_for_pick(&resolved, board_id, reference);
    };
    let body_ids = ctx
        .keycaps_preview
        .as_ref()
        .map(|keycaps| {
            keycaps
                .bodies
                .iter()
                .map(|body| body.id.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let pick_source = ctx
        .keycaps_preview
        .as_ref()
        .zip(ctx.rendered_keycaps_generation)
        .map(|(keycaps, rendered_generation)| LayoutKeycapPickSource {
            scope: &keycaps.scope,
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
        .or_else(|| procedural_part_for_pick(&preview.resolved_document, board_id, reference))
}

pub(super) fn handle_assembly_signal(ctx: &AssemblySignalContext, event: ScopedViewerSignal) {
    if !event.is_current()
        || !ctx
            .source
            .as_ref()
            .is_some_and(|source| source.is_current(&ctx.runtime))
    {
        return;
    }
    if let Some(preview) = ctx.preview.as_ref() {
        if !owner_is_current(
            &preview.owner.scope,
            preview.owner.snapshot_token,
            &event.identity.scope,
            event.identity.snapshot_token,
        ) {
            return;
        }
    } else if let Some(procedural) = ctx.procedural_fallback.as_ref() {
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
    match event.kind {
        ViewerSignalKind::StageClicked {
            reference,
            client_x,
            client_y,
            modifiers,
        } => {
            let Some(on_client_pick) = ctx.on_pick_at_client else {
                return;
            };
            let model = ctx.runtime.model();
            if model.active_board_id != event_scope.board_id
                || model.active_instance_id != event_scope.instance_id
            {
                return;
            }
            let reference = if ctx.retained {
                model
                    .accepted
                    .as_ref()
                    .and_then(|accepted| {
                        reference.as_deref().and_then(|id| {
                            resolve_pick_part_id(ctx, accepted, &event_scope.board_id, id)
                        })
                    })
                    .or(reference)
            } else {
                reference
            };
            on_client_pick.call((reference, client_x, client_y, modifiers));
        }
        ViewerSignalKind::Picked(reference) => {
            if ctx.on_pick_at_client.is_some() {
                return;
            }
            let model = ctx.runtime.model();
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
                    &ctx.runtime,
                    &ctx.selection,
                    ContextRequest {
                        scope: event_scope.clone(),
                        context,
                        mode: SelectionMode::Replace,
                    },
                );
            };
            if let Some(preview) = ctx.preview.as_ref()
                && let Some(module_id) = if ctx.retained {
                    mounted_module_for_pick(
                        &resolved_document_for(ctx.store, accepted),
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
                if let Some(on_pick) = ctx.on_mounted_module_pick {
                    on_pick.call(module_id);
                } else {
                    submit(TreeContext::MountedModule {
                        board_id: preview.owner.scope.board_id.clone(),
                        module_id,
                    });
                }
                return;
            }
            let Some(part_id) =
                resolve_pick_part_id(ctx, accepted, &event_scope.board_id, &reference)
            else {
                if let Some(on_empty) = ctx.on_empty_click {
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
            if ctx.on_pick_at_client.is_some() {
                return;
            }
            if let Some(on_empty) = ctx.on_empty_click {
                on_empty.call(());
            }
        }
        ViewerSignalKind::Failed(message) => ctx.runtime.report(message),
        _ => {}
    }
}

pub(super) fn handle_display_change(ctx: &mut AssemblyDisplayContext, event: ScopedDisplayChange) {
    let current = |scope: &Scope, token: SnapshotToken| {
        owner_is_current(
            scope,
            token,
            &event.identity.scope,
            event.identity.snapshot_token,
        )
    };
    let matches_source = match (ctx.preview.as_ref(), ctx.procedural_fallback.as_ref()) {
        (Some(preview), _) => {
            current(&preview.owner.scope, preview.owner.snapshot_token)
                && (ctx.retained || preview.lease.matches(&preview.owner))
        }
        (None, Some(procedural)) => current(&procedural.scope, procedural.snapshot_token),
        (None, None) => false,
    };
    if event.is_current()
        && matches_source
        && ctx
            .source
            .as_ref()
            .is_some_and(|source| source.is_current(&ctx.runtime))
    {
        ctx.display.set(event.display);
    }
}
