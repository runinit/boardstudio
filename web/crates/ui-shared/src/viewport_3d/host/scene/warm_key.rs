use super::*;
use crate::viewport_3d::geometry::{enabled_board_reference, legacy_key_bindings};
use boardstudio_model::model::{Board, Contour, ProjectDoc, Transform};
use boardstudio_web_runtime::case_generation_lifecycle::CaseSceneFidelity;
use boardstudio_web_runtime::case_preview::CapturedCaseInputs;
use std::{
    cell::RefCell,
    collections::BTreeSet,
    hash::{DefaultHasher, Hash, Hasher},
};

use super::case_projection::WarmBaseOwner;

pub(in crate::viewport_3d::host) fn hash_scope(scope: &Scope, hash: &mut DefaultHasher) {
    (
        scope.session_epoch.0,
        &scope.document_id,
        &scope.board_id,
        &scope.instance_id,
    )
        .hash(hash);
}

pub(in crate::viewport_3d::host) fn hash_models(
    rows: Option<&ModelDeliveryRows>,
    hash: &mut DefaultHasher,
) {
    let models = rows.map_or(&[][..], |rows| rows.delivered.as_slice());
    models.len().hash(hash);
    for model in models {
        model.id.hash(hash);
        model
            .matrix
            .map(|matrix| matrix.map(f64::to_bits))
            .hash(hash);
        Rc::as_ptr(&model.mesh).hash(hash);
        // The saved scene retains its buffers even after a new delivery replaces
        // the outer ValidatedMesh allocation.
        model.mesh.positions.as_ptr().hash(hash);
        model.mesh.normals.as_ptr().hash(hash);
        model.mesh.colors.as_deref().map(<[f32]>::as_ptr).hash(hash);
        if let Some(step) = &model.mesh.vendor_step {
            hash_floats(&step.line_render_positions, hash);
        }
    }
}

pub(in crate::viewport_3d::host) fn hash_contours(
    thickness: f64,
    contours: &[Contour],
    hash: &mut DefaultHasher,
) {
    thickness.to_bits().hash(hash);
    contours.len().hash(hash);
    for contour in contours {
        (contour.hole, contour.points.len()).hash(hash);
        for point in &contour.points {
            (point.x.to_bits(), point.y.to_bits()).hash(hash);
        }
    }
}

pub(in crate::viewport_3d::host) fn hash_reference(
    reference: Option<&boardstudio_model::model::BoardReference>,
    hash: &mut DefaultHasher,
) {
    reference
        .map(|reference| {
            [
                reference.pose.at.x,
                reference.pose.at.y,
                reference.pose.rotation,
                reference.elevation,
            ]
            .map(f64::to_bits)
        })
        .hash(hash);
}

// Memoized `hash_procedural` serialization keyed by the captured-case
// allocation identity PLUS session/document/revision/board. The `Weak`
// keeps the allocation's address reserved (no ABA: a freed captured tuple's
// address can never be matched by a later allocation while an entry lives),
// and the session epoch + document id keep projects that share a board id
// and revision (e.g. all demos at `demo-board` revision 0) apart.
// A small `Vec` (linear scan, cleared past 8 entries) keeps the
// `thread_local!` initializer `const` without a `HashMap`.
pub(in crate::viewport_3d::host) struct ProceduralInputsKey {
    captured: std::rc::Weak<CapturedCaseInputs>,
    session_epoch: boardstudio_application::SessionEpoch,
    document_id: String,
    revision: u64,
    board_id: String,
}

impl PartialEq for ProceduralInputsKey {
    fn eq(&self, other: &Self) -> bool {
        std::rc::Weak::ptr_eq(&self.captured, &other.captured)
            && self.session_epoch == other.session_epoch
            && self.document_id == other.document_id
            && self.revision == other.revision
            && self.board_id == other.board_id
    }
}

thread_local! {
    static PROCEDURAL_INPUTS_CACHE: RefCell<Vec<(ProceduralInputsKey, Vec<u8>)>> =
        const { RefCell::new(Vec::new()) };
}

pub(in crate::viewport_3d::host) fn clear_procedural_inputs_cache() {
    PROCEDURAL_INPUTS_CACHE.with(|cache| cache.borrow_mut().clear());
}

pub(in crate::viewport_3d::host) fn procedural_cache_get(
    key: &ProceduralInputsKey,
) -> Option<Vec<u8>> {
    PROCEDURAL_INPUTS_CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|(entry, _)| entry == key)
            .map(|(_, bytes)| bytes.clone())
    })
}

pub(in crate::viewport_3d::host) fn procedural_cache_insert(
    key: ProceduralInputsKey,
    bytes: Vec<u8>,
) -> Vec<u8> {
    PROCEDURAL_INPUTS_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        // Drop entries whose captured tuple is gone before the size cap.
        cache.retain(|(entry, _)| entry.captured.strong_count() > 0);
        if cache.len() >= 8 {
            cache.clear();
        }
        cache.push((key, bytes.clone()));
    });
    bytes
}

pub(in crate::viewport_3d::host) fn procedural_hash_inputs(
    captured: &Rc<CapturedCaseInputs>,
    scope: &Scope,
    document: &ProjectDoc,
    transforms: &[Transform],
    board: &Board,
) -> Result<Vec<u8>, String> {
    let key = ProceduralInputsKey {
        captured: Rc::downgrade(captured),
        session_epoch: scope.session_epoch,
        document_id: document.id.clone(),
        revision: document.revision,
        board_id: board.id.clone(),
    };
    if let Some(hit) = procedural_cache_get(&key) {
        return Ok(hit);
    }
    // The Case revision, board surfaces and CAD meshes never enter this fingerprint.
    let parts = boardstudio_web_ui_model::tree::board_visible_parts(document, &board.id);
    let definitions: BTreeSet<_> = parts.iter().map(|part| &part.definition_id).collect();
    let definitions: Vec<_> = document
        .definitions
        .iter()
        .filter(|definition| definitions.contains(&definition.id))
        .map(|definition| {
            let inferred_pads = (definition.courtyard.len() < 3).then(|| {
                definition
                    .pads
                    .iter()
                    .map(|pad| (pad.at, pad.size, pad.rotation))
                    .collect::<Vec<_>>()
            });
            (
                &definition.id,
                &definition.kind,
                definition.keycap,
                &definition.courtyard,
                inferred_pads,
            )
        })
        .collect();
    let parts: Vec<_> = parts
        .into_iter()
        .map(|part| {
            (
                &part.id,
                &part.definition_id,
                &part.reference,
                part.pose,
                &part.side,
                part.keycap,
                part.is_visual_only(),
            )
        })
        .collect();
    let inputs = serde_json::to_vec(&(
        &document.id,
        &board.id,
        parts,
        definitions,
        transforms,
        &document.matrices,
        &document.keycaps,
        &document.keymap,
        legacy_key_bindings(document, &board.id),
    ))
    .map_err(|error| error.to_string())?;
    Ok(procedural_cache_insert(key, inputs))
}

pub(in crate::viewport_3d::host) fn hash_procedural(
    captured: &Rc<CapturedCaseInputs>,
    scope: &Scope,
    document: &ProjectDoc,
    transforms: &[Transform],
    board: &Board,
    hash: &mut DefaultHasher,
) -> Result<(), String> {
    procedural_hash_inputs(captured, scope, document, transforms, board)?.hash(hash);
    hash_reference(enabled_board_reference(document, &board.id), hash);
    Ok(())
}

pub(in crate::viewport_3d::host) fn hash_floats(values: &[f32], hash: &mut DefaultHasher) {
    values.len().hash(hash);
    for chunk in values.chunks(64) {
        let mut bytes = [[0; 4]; 64];
        for (dst, value) in bytes.iter_mut().zip(chunk) {
            *dst = value.to_le_bytes();
        }
        hash.write(bytes[..chunk.len()].as_flattened());
    }
}

pub(in crate::viewport_3d::host) fn body_geometry_hash(positions: &[f32], normals: &[f32]) -> u64 {
    let mut hash = DefaultHasher::new();
    hash_floats(positions, &mut hash);
    hash_floats(normals, &mut hash);
    hash.finish()
}

/// Parts whose keycap is a generated CAD body, so no procedural keycap is drawn.
pub(in crate::viewport_3d::host) fn cad_keycap_parts(
    keycaps_preview: Option<&KeycapsCadPreview>,
) -> BTreeSet<&str> {
    keycaps_preview
        .into_iter()
        .flat_map(|keycaps| keycaps.bodies.iter())
        .filter_map(|body| body.id.strip_prefix("keycap:"))
        .collect()
}

/// Pointer identity of a shared allocation. Holding the `Weak` keeps the
/// allocation's address reserved, so a later allocation can never reuse it (no
/// ABA) while the scene contents it identifies stay owned by the runtime.
pub(in crate::viewport_3d::host) struct SameRc<T: ?Sized>(Weak<T>);

impl<T: ?Sized> Clone for SameRc<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: ?Sized> PartialEq for SameRc<T> {
    fn eq(&self, other: &Self) -> bool {
        Weak::ptr_eq(&self.0, &other.0)
    }
}

pub(in crate::viewport_3d::host) struct SameArc<T: ?Sized>(std::sync::Weak<T>);

impl<T: ?Sized> Clone for SameArc<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: ?Sized> PartialEq for SameArc<T> {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Weak::ptr_eq(&self.0, &other.0)
    }
}

/// A `Scope` with the visit epoch removed: warm keys must survive tab
/// round trips, which bump `scope_epoch` without moving location.
pub(in crate::viewport_3d::host) type ScopeLocation = (
    boardstudio_application::SessionEpoch,
    String,
    String,
    Option<String>,
);

pub(in crate::viewport_3d::host) fn scope_location(scope: &Scope) -> ScopeLocation {
    (
        scope.session_epoch,
        scope.document_id.clone(),
        scope.board_id.clone(),
        scope.instance_id.clone(),
    )
}

/// Every input `project_source` reads for a warm-cacheable source. Two equal
/// keys project identical payloads, so a cached payload can stand in for a
/// fresh projection.
#[derive(Clone, PartialEq)]
pub(in crate::viewport_3d::host) struct WarmSceneKey {
    source: WarmSource,
    theme: String,
    board_style: &'static str,
    /// The generation and location of the keycap bodies appended.
    keycaps: Option<(u64, ScopeLocation)>,
}

/// A Case result body's id + mesh buffer identities (positions, normals).
pub(in crate::viewport_3d::host) type WarmBodyMesh = (String, SameRc<[f32]>, SameRc<[f32]>);

/// A delivered model's id, mesh identity (a re-delivered STEP/normals/colors
/// mesh is a new allocation even at the same vertex count) and placement.
pub(in crate::viewport_3d::host) type WarmModel = (
    String,
    SameRc<boardstudio_web_runtime::model_delivery::ValidatedMesh>,
    Option<[f64; 16]>,
);

pub(in crate::viewport_3d::host) fn warm_models(
    model_rows: Option<&ModelDeliveryRows>,
) -> Vec<WarmModel> {
    model_rows
        .into_iter()
        .flat_map(|rows| &rows.delivered)
        .map(|model| {
            (
                model.id.clone(),
                SameRc(Rc::downgrade(&model.mesh)),
                model.matrix,
            )
        })
        .collect()
}

#[derive(Clone, PartialEq)]
pub(in crate::viewport_3d::host) struct WarmCompanionCase {
    identity: HalfSceneIdentity,
    scope: ScopeLocation,
    fidelity: Option<CaseSceneFidelity>,
    prepared: Option<SameRc<boardstudio_model::model::PreparedCaseAssemblyIR>>,
    mechanical: Option<SameRc<boardstudio_model::model::MechanicalAssembly>>,
    token: Option<SnapshotToken>,
    bodies: Vec<WarmBodyMesh>,
    preview: Option<SameRc<NativePreviewSnapshot>>,
    models: Vec<WarmModel>,
    keycaps: Option<(u64, ScopeLocation)>,
}

#[allow(clippy::type_complexity)]
pub(in crate::viewport_3d::host) fn warm_case_half_parts(
    scope: &Scope,
    cad_scene: Option<&CadScene>,
    preview: Option<&Rc<NativePreviewSnapshot>>,
    model_rows: Option<&ModelDeliveryRows>,
) -> Option<(
    Option<CaseSceneFidelity>,
    Option<SameRc<boardstudio_model::model::PreparedCaseAssemblyIR>>,
    Option<SameRc<boardstudio_model::model::MechanicalAssembly>>,
    Option<SnapshotToken>,
    Vec<WarmBodyMesh>,
    Option<SameRc<NativePreviewSnapshot>>,
    Vec<WarmModel>,
)> {
    let prepared = cad_scene.map(|scene| SameRc(Rc::downgrade(&scene.prepared)));
    let mechanical = cad_scene
        .and_then(|scene| scene.mechanical.as_ref())
        .map(|assembly| SameRc(Rc::downgrade(assembly)));
    let bodies = cad_scene.map_or_else(Vec::new, |scene| {
        scene
            .result
            .bodies
            .iter()
            .map(|body| {
                (
                    body.id.clone(),
                    SameRc(Rc::downgrade(&body.positions)),
                    SameRc(Rc::downgrade(&body.normals)),
                )
            })
            .collect()
    });
    let preview = preview
        .filter(|preview| {
            preview.owner.scope.same_location(scope) && preview.lease.matches(&preview.owner)
        })
        .map(|preview| SameRc(Rc::downgrade(preview)));
    if prepared.is_none() && preview.is_none() {
        return None;
    }
    Some((
        cad_scene.map(|scene| scene.fidelity),
        prepared,
        mechanical,
        cad_scene.map(|scene| scene.token),
        bodies,
        preview,
        warm_models(model_rows),
    ))
}

#[derive(Clone, PartialEq)]
pub(in crate::viewport_3d::host) enum WarmSource {
    Case {
        /// `Exact` scenes stay warm so an unedited return skips reprojection;
        /// only `Draft` stays unkeyed. `fidelity` pins whether the scene
        /// came from completed worker output or preview-only Case data.
        fidelity: Option<CaseSceneFidelity>,
        // Content identities, not the `CadScene` allocation: scope-epoch
        // rebinds re-wrap the same payloads in a fresh `Rc`. `prepared`
        // pins the geometry recipe; `bodies` pins the actual result mesh
        // buffers the payload is built from (a regenerated result must
        // miss even when it shares the recipe).
        prepared: Option<SameRc<boardstudio_model::model::PreparedCaseAssemblyIR>>,
        // Pin the resolved mechanical assembly too so battery placement, stack
        // Z, and layer changes invalidate warm scene reuse even if meshes stay
        // unchanged.
        mechanical: Option<SameRc<boardstudio_model::model::MechanicalAssembly>>,
        // The scene's snapshot token: payload identities survive a
        // scope-epoch rebind (same token, warm hit) but a token rebind
        // must miss even if a future rebind keeps payloads in place.
        token: Option<SnapshotToken>,
        bodies: Vec<WarmBodyMesh>,
        preview: Option<SameRc<NativePreviewSnapshot>>,
        base_owner: WarmBaseOwner,
        models: Vec<WarmModel>,
        companion: Option<Box<WarmCompanionCase>>,
    },
    Layout {
        preview: SameRc<LayoutPreviewSnapshot>,
        models: Vec<WarmModel>,
    },
    Procedural {
        location: ScopeLocation,
        token: SnapshotToken,
        revision: u64,
        // Matches `ProceduralLayoutSnapshot::PartialEq`; its contours and
        // thickness derive from this document and scene.
        document: SameArc<boardstudio_model::model::ProjectDoc>,
        scene: SameArc<boardstudio_model::model::SceneDelta>,
    },
}

/// The warm cache key for `source`, or `None` when the projection must not be
/// cached: draft Case or interactive Parts sources, and keycap bodies outside
/// `identity` (so `project_source` still reports that mismatch).
pub(in crate::viewport_3d::host) fn warm_scene_key(
    source: &ViewportSource,
    identity: (&Scope, SnapshotToken, u64),
    theme: &str,
    board_style: &'static str,
    model_rows: Option<&ModelDeliveryRows>,
    keycaps_preview: Option<&KeycapsCadPreview>,
    companion: Option<&CompanionHalfSource>,
) -> Option<WarmSceneKey> {
    let (scope, _, _) = identity;
    let source = match source {
        ViewportSource::Layout(preview, _) => WarmSource::Layout {
            preview: SameRc(Rc::downgrade(preview)),
            models: warm_models(model_rows),
        },
        ViewportSource::ProceduralLayout(procedural) => {
            if procedural.transient_preview {
                return None;
            }
            WarmSource::Procedural {
                location: scope_location(&procedural.scope),
                token: procedural.snapshot_token,
                revision: procedural.revision,
                document: SameArc(std::sync::Arc::downgrade(&procedural.document)),
                scene: SameArc(std::sync::Arc::downgrade(&procedural.scene)),
            }
        }
        ViewportSource::Case(case) => {
            if case.scene.as_ref().is_some_and(|scene| scene.is_draft()) {
                return None;
            }
            let (fidelity, prepared, mechanical, token, bodies, preview, models) =
                warm_case_half_parts(
                    scope,
                    case.scene.as_deref(),
                    case.preview.as_ref(),
                    model_rows,
                )?;
            let companion_key = if let Some(comp) = companion {
                if comp.scene.as_ref().is_some_and(|scene| scene.is_draft()) {
                    return None;
                }
                let (c_fid, c_prep, c_mech, c_tok, c_bodies, c_prev, c_models) =
                    warm_case_half_parts(
                        &comp.scope,
                        comp.scene.as_deref(),
                        comp.preview.as_ref(),
                        comp.model_rows.as_ref(),
                    )?;
                let c_keycaps = match &comp.keycaps_preview {
                    Some(k) if !k.scope.same_location(&comp.scope) => return None,
                    Some(k) => Some((k.generation, scope_location(&k.scope))),
                    None => None,
                };
                Some(Box::new(WarmCompanionCase {
                    identity: comp.identity.clone(),
                    scope: scope_location(&comp.scope),
                    fidelity: c_fid,
                    prepared: c_prep,
                    mechanical: c_mech,
                    token: c_tok,
                    bodies: c_bodies,
                    preview: c_prev,
                    models: c_models,
                    keycaps: c_keycaps,
                }))
            } else {
                None
            };
            WarmSource::Case {
                fidelity,
                prepared,
                mechanical,
                token,
                bodies,
                preview,
                base_owner: WarmBaseOwner::acquire(),
                models,
                companion: companion_key,
            }
        }
        ViewportSource::Parts(_, _) => return None,
    };
    let keycaps = match keycaps_preview {
        Some(keycaps) if !keycaps.scope.same_location(scope) => return None,
        Some(keycaps) => Some((keycaps.generation, scope_location(&keycaps.scope))),
        None => None,
    };
    Some(WarmSceneKey {
        source,
        theme: theme.to_owned(),
        board_style,
        keycaps,
    })
}
