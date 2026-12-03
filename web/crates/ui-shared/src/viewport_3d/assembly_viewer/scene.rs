use super::super::{
    ProceduralLayoutSnapshot, ViewerFocusRequest, ViewportSource,
    geometry::procedural_part_for_pick,
    live_preview::{
        LiveBaseline, LivePreviewResolution, build_live_preview_buffers,
        is_pose_only_board_compatible,
    },
    sources::KeycapsCadPreviewState,
};
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::model::{ProjectDoc, SceneDelta};
use boardstudio_web_host::renderer_host::LivePreviewBuffers;
use boardstudio_web_runtime::{
    layout_viewer_source::LayoutPreviewSnapshot,
    model_delivery::ModelDeliveryRows,
    runtime::{KeycapsCadPreview, KeycapsPreviewInput, Runtime},
};
use boardstudio_web_ui_model::{
    AppStore,
    finding_navigation::{
        FindingNavigationTarget, FocusedFinding, KeycapsFitState, finding_navigation_target,
        target_board_id,
    },
};
use std::{cell::RefCell, rc::Rc, sync::Arc};

/// The procedural first-frame source for the accepted snapshot, reused while
/// `(scope, token, revision)` and the accepted document/scene are unchanged.
/// `Viewport3D` keys its projection cache on the source's address, so a fresh
/// `Rc` per render would re-project, resubmit and bump `camera_revision` forever.
pub(super) fn cached_procedural_snapshot(
    cache: &RefCell<Option<Rc<ProceduralLayoutSnapshot>>>,
    scope: Scope,
    accepted: &AcceptedSnapshot,
    resolved_document: &Arc<ProjectDoc>,
    scene: &Arc<SceneDelta>,
    transient_preview: bool,
) -> Option<Rc<ProceduralLayoutSnapshot>> {
    if let Some(cached) = cache.borrow().as_ref().filter(|cached| {
        cached.scope == scope
            && cached.snapshot_token == accepted.token
            && cached.revision == accepted.document.revision
            && cached.transient_preview == transient_preview
            && Arc::ptr_eq(&cached.document, resolved_document)
            && Arc::ptr_eq(&cached.scene, scene)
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
pub(super) fn resolved_document_for(
    store: Option<AppStore>,
    accepted: &AcceptedSnapshot,
) -> Arc<ProjectDoc> {
    if let Some(store) = store {
        return store.resolved_document_or(accepted);
    }
    match boardstudio_application::resolved_document(&accepted.document) {
        std::borrow::Cow::Borrowed(_) => accepted.document.clone(),
        std::borrow::Cow::Owned(document) => Arc::new(document),
    }
}

#[derive(Clone)]
pub(in crate::viewport_3d) struct RetainedCanonicalScene {
    pub(in crate::viewport_3d) preview: Rc<LayoutPreviewSnapshot>,
    pub(in crate::viewport_3d) model_rows: Option<ModelDeliveryRows>,
    pub(in crate::viewport_3d) keycaps: Option<Rc<KeycapsCadPreview>>,
}

thread_local! {
    // The warm projection cache clears this slot with the parked canvas at scope changes.
    static WARM_CANONICAL: Rc<RefCell<Option<RetainedCanonicalScene>>> = Rc::default();
}

pub(in crate::viewport_3d) fn warm_canonical() -> Rc<RefCell<Option<RetainedCanonicalScene>>> {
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
            delivered_parts: super::super::host::layout_delivered_parts(
                preview,
                self.model_rows.as_ref(),
            ),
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

pub(super) struct LivePreviewCache {
    baseline: Rc<LayoutPreviewSnapshot>,
    target: Arc<SceneDelta>,
    keycaps_generation: Option<u64>,
    resolution: LivePreviewResolution,
}

pub(super) fn retained_pick_part(
    document: &ProjectDoc,
    board_id: &str,
    reference: &str,
) -> Option<String> {
    let id = reference
        .strip_prefix("keycap:")
        .or_else(|| reference.strip_prefix("keycap-legend:"))
        .unwrap_or(reference);
    procedural_part_for_pick(document, board_id, id)
}

/// Renderer object IDs that show a selected Part: its housing or delivered model
/// (Layout names delivered models after their exact Part, so mirrored halves that
/// share a `reference` highlight independently) and its keycap and legend.
pub(super) fn selection_highlight_ids(part_ids: &[String]) -> Vec<String> {
    part_ids
        .iter()
        .flat_map(|id| {
            [
                id.clone(),
                format!("keycap:{id}"),
                format!("keycap-legend:{id}"),
                format!("{}{id}", super::super::geometry::PROCEDURAL_KEYCAP_PREFIX),
                format!("{}{id}", super::super::geometry::PROCEDURAL_LEGEND_PREFIX),
            ]
        })
        .collect()
}

pub(super) struct AssemblySceneInputs<'a> {
    pub(super) runtime: &'a Runtime,
    pub(super) store: Option<AppStore>,
    pub(super) current: Option<(Scope, &'a AcceptedSnapshot)>,
    pub(super) canonical_preview: Option<Rc<LayoutPreviewSnapshot>>,
    pub(super) live_display_preview: Option<&'a Arc<SceneDelta>>,
    pub(super) preview_error: Option<&'a str>,
    pub(super) keycaps_fit: Option<&'a KeycapsFitState>,
    pub(super) keycaps_input: Option<&'a KeycapsPreviewInput>,
    pub(super) keycaps: &'a KeycapsCadPreviewState,
    pub(super) procedural_cache: &'a RefCell<Option<Rc<ProceduralLayoutSnapshot>>>,
    pub(super) retained_canonical: &'a RefCell<Option<RetainedCanonicalScene>>,
    pub(super) live_cache: &'a RefCell<Option<LivePreviewCache>>,
}

pub(super) struct ResolvedAssemblyScene {
    pub(super) preview: Option<Rc<LayoutPreviewSnapshot>>,
    pub(super) model_rows: Option<ModelDeliveryRows>,
    pub(super) keycaps_preview: Option<Rc<KeycapsCadPreview>>,
    pub(super) live_preview: Option<Rc<LivePreviewBuffers>>,
    pub(super) procedural_fallback: Option<Rc<ProceduralLayoutSnapshot>>,
    pub(super) source: Option<ViewportSource>,
    pub(super) retained: bool,
}

pub(super) fn resolve_assembly_scene(inputs: AssemblySceneInputs<'_>) -> ResolvedAssemblyScene {
    let resolved = inputs.current.as_ref().map(|(_, accepted)| {
        inputs.canonical_preview.as_ref().map_or_else(
            || resolved_document_for(inputs.store, accepted),
            |preview| preview.resolved_document.clone(),
        )
    });
    let mut canonical = None;
    let mut retained_for = None;
    let mut live_preview = None;

    if let Some(((scope, accepted), resolved)) = inputs.current.as_ref().zip(resolved.as_ref()) {
        let mut retained = inputs.retained_canonical.borrow_mut();
        if inputs.preview_error.is_some()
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
            inputs.live_cache.borrow_mut().take();
        }
        if let Some(preview) = inputs.canonical_preview {
            let model_rows = inputs.runtime.layout_model_delivery(&preview);
            let keycaps_preview = inputs.keycaps.preview.as_ref().filter(|caps| {
                inputs
                    .keycaps_input
                    .is_some_and(|input| caps.scope == input.scope && caps.specs == input.specs)
            });
            // A stale fit can have no CAD input while its new snapshot is being
            // assessed. Keep the retained CAD bodies through that interval.
            let awaiting_fit = retained.as_ref().is_some_and(|base| base.keycaps.is_some())
                && inputs.keycaps_fit.is_some_and(|fit| {
                    fit.refreshing
                        || fit.source.scope != *scope
                        || fit.source.token != accepted.token
                        || fit.source.revision != accepted.document.revision
                });
            let canonical_ready = inputs.preview_error.is_none()
                && model_rows.is_some()
                && ((inputs.keycaps_input.is_none() && !awaiting_fit)
                    || keycaps_preview.is_some()
                    || inputs.keycaps.error.is_some());
            // A prepare already in flight may finish during the next drag. Keep
            // the uploaded scene and its model/keycap rows for the whole gesture.
            if canonical_ready && inputs.live_display_preview.is_none() {
                *retained = Some(RetainedCanonicalScene {
                    preview,
                    model_rows,
                    keycaps: keycaps_preview.cloned(),
                });
                inputs.live_cache.borrow_mut().take();
            }
        }

        if let Some(base) = retained.as_ref() {
            let preview = &base.preview;
            let lease_current = preview.owner.snapshot_token == accepted.token
                && preview.lease.matches(&preview.owner);
            if !lease_current {
                retained_for = Some((scope.clone(), accepted.token, accepted.document.revision));
            }
            if !lease_current || inputs.live_display_preview.is_some() {
                let target = inputs.live_display_preview.unwrap_or(&accepted.scene);
                let keycaps_generation = base.keycaps.as_ref().map(|caps| caps.generation);
                let mut cache = inputs.live_cache.borrow_mut();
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
                        if inputs.live_display_preview.is_none() {
                            retained.take();
                        }
                    }
                }
            } else {
                canonical = Some(base.clone());
            }
        }
    } else {
        inputs.retained_canonical.borrow_mut().take();
        inputs.live_cache.borrow_mut().take();
    }

    let (preview, model_rows, keycaps_preview) = canonical.map_or((None, None, None), |base| {
        (Some(base.preview), base.model_rows, base.keycaps)
    });
    let procedural_fallback =
        if preview.is_none() {
            inputs.current.as_ref().zip(resolved.as_ref()).and_then(
                |((scope, accepted), resolved)| {
                    cached_procedural_snapshot(
                        inputs.procedural_cache,
                        scope.clone(),
                        accepted,
                        resolved,
                        inputs.live_display_preview.unwrap_or(&accepted.scene),
                        inputs.live_display_preview.is_some(),
                    )
                },
            )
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

    ResolvedAssemblyScene {
        preview,
        model_rows,
        keycaps_preview,
        live_preview,
        procedural_fallback,
        source,
        retained,
    }
}

pub(super) fn resolve_focus_request(
    runtime: &Runtime,
    preview: Option<&LayoutPreviewSnapshot>,
    focused_finding: Option<&FocusedFinding>,
) -> Option<ViewerFocusRequest> {
    let focused = focused_finding?;
    let preview = preview?;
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::{SessionEpoch, SnapshotToken};
    use boardstudio_web_runtime::test_support::{TestDoc, empty_scene};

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
