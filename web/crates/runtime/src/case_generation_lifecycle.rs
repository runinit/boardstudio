//! Admission state for automatic Case preview generation.
//!
//! Session remains the authority for accepting a generation request. This
//! state only prevents the presentation from repeatedly dispatching the same
//! request after status notifications.
use crate::fingerprint::content_fingerprint;
use boardstudio_application::AcceptedSnapshot;
use boardstudio_application::{GenerationStatus, Scope, SessionEpoch, SnapshotToken};
use boardstudio_core_mechanical::mechanical::MechanicalInputs;
#[cfg(test)]
use boardstudio_core_mechanical::mechanical::{MechanicalTarget, effective_inputs};
use boardstudio_model::model::{ProjectDoc, SceneDelta};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Weak};

const PHYSICAL_FINGERPRINT_CACHE_CAP: usize = 8;

/// Release the cached physical fingerprints so the next project never reuses
/// the previous project's Case result identity. Called when the accepted
/// project changes, alongside [`crate::captured_case::clear_captured_case_caches`].
pub(crate) fn clear_physical_fingerprint_cache() {
    PHYSICAL_FINGERPRINT_CACHE.with(|cache| cache.borrow_mut().clear());
}
pub const AUTO_GENERATION_DEBOUNCE_MS: u32 = 40;

struct PhysicalFingerprintCacheEntry {
    doc_weak: Weak<ProjectDoc>,
    scene_weak: Weak<SceneDelta>,
    token: SnapshotToken,
    session_epoch: SessionEpoch,
    doc_revision: u64,
    scene_revision: u64,
    scope: Scope,
    value: Option<[u8; 32]>,
}

thread_local! {
    static PHYSICAL_FINGERPRINT_CACHE: RefCell<VecDeque<PhysicalFingerprintCacheEntry>> =
        const { RefCell::new(VecDeque::new()) };
}

#[cfg(test)]
thread_local! {
    static PHYSICAL_FINGERPRINT_COMPUTE_COUNT: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// Which pipeline produced a [`CadScene`].
///
/// `FastPreview` is the Tier 1 placeholder shown before accepted exact CAD
/// arrives; `Exact` is completed cad-worker output. Every completed-output gate
/// (rebind, warm display, collision, handles, export) keys on
/// [`CaseSceneFidelity::Exact`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseSceneFidelity {
    /// Tier 1 `BodyOp` preview mesh (render-only, never export input).
    FastPreview,
    Exact,
}

#[derive(Clone)]
pub struct CadScene {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub snapshot: AcceptedSnapshot,
    pub result: boardstudio_web_host::cad_jobs::CadResult,
    /// Shared IR payloads: scene clones/rebinds are O(1) (`Rc::make_mut`
    /// copies only when a rebind rewrites revisions).
    pub prepared: Rc<boardstudio_model::model::PreparedCaseAssemblyIR>,
    pub physical_fingerprint: Option<[u8; 32]>,
    pub mechanical: Option<Rc<boardstudio_model::model::MechanicalAssembly>>,
    pub fidelity: CaseSceneFidelity,
    pub contours: Rc<[boardstudio_model::model::Contour]>,
}

impl CadScene {
    /// Completed worker output: rebindable, warm-displayable, and admitted to
    /// collision checks, handles, export and pose-only drag gating.
    pub fn is_exact(&self) -> bool {
        self.fidelity == CaseSceneFidelity::Exact
    }

    /// Tier 1 placeholder shown before exact CAD arrives.
    pub fn is_fast_preview(&self) -> bool {
        self.fidelity == CaseSceneFidelity::FastPreview
    }
}

pub(crate) fn current_cad_scene(
    cached: &mut Option<Rc<CadScene>>,
    current_scope: &Scope,
    accepted: &AcceptedSnapshot,
) -> Option<Rc<CadScene>> {
    let scene = cached.as_ref()?;
    if !scene.scope.same_location(current_scope) {
        return None;
    }
    // Rebind on ANY scope mismatch, not only token changes: a same-location
    // round trip (Case -> Keycaps -> Case) bumps `scope_epoch` with the same
    // token, and strict `scope ==` consumers would otherwise reject the
    // retained scene and rerun a full CAD build. Token rebinds additionally
    // require the completed-result gate below.
    let token_rebind = scene.token != accepted.token
        && may_rebind_completed_case_result(
            scene.fidelity,
            &scene.scope,
            scene.token,
            scene.physical_fingerprint,
            current_scope,
            accepted.token,
            physical_case_fingerprint(accepted, current_scope),
        );
    if token_rebind || scene.scope != *current_scope {
        // Take the cached scene first so the slot never holds a stale-scope
        // scene. Note `old` stays alive through the clone below, so the
        // token-rebind `Rc::make_mut` calls on `prepared`/`mechanical`
        // COPY (fresh allocations) — warm-cache keys keyed on payload
        // identity rely on the token in the key, not on this copying.
        let old = cached.take()?;
        let mut rebound = (*old).clone();
        rebound.scope = current_scope.clone();
        if token_rebind {
            rebound.token = accepted.token;
            rebound.snapshot = accepted.clone();
            let revision = accepted.document.revision;
            rebound.result.revision = revision;
            let prepared = Rc::make_mut(&mut rebound.prepared);
            prepared.revision = revision;
            for body in &mut prepared.bodies {
                body.revision = revision;
            }
            if let Some(mechanical) = rebound.mechanical.as_mut().map(Rc::make_mut) {
                mechanical.revision = revision;
                mechanical.case.revision = revision;
                for body in &mut mechanical.case.bodies {
                    body.revision = revision;
                }
            }
        }
        *cached = Some(Rc::new(rebound));
    }
    cached.as_ref().cloned()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseGenerationOwner {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
}

/// Admission state for automatic Case preview generation.
///
/// `enabled` is the single live-preview/automatic-generation switch (the old
/// duplicate `CaseGenerationState.live_preview` signal was merged into it):
/// the Case toolbar's Live preview toggle writes it, and the viewport and
/// panel read it via `automatic.read().enabled()`.
#[derive(Default)]
pub struct AutomaticCaseGeneration {
    enabled: bool,
    attempted: Option<CaseGenerationOwner>,
    debounce_sequence: Cell<u64>,
}

/// Fingerprint the committed physical inputs that determine a Case result.
/// Snapshot tokens/revisions are intentionally excluded; owner identity is checked
/// separately before a completed result can be rebound. In-flight work never uses
/// this relaxation.
///
/// The hash covers the typed [`MechanicalInputs`] Core resolves for this target —
/// board contours, the resolved configuration, effective parts and gasket
/// supports — plus the referenced definitions, board references, assets,
/// modules and revision-relevant physical fields. New enclosure IR fields
/// invalidate caches automatically because whole typed values are hashed;
/// there is no JSON-key allowlist to extend.
pub fn physical_case_fingerprint(snapshot: &AcceptedSnapshot, scope: &Scope) -> Option<[u8; 32]> {
    if !crate::model_delivery::accepted_matches_scope(snapshot, scope) {
        return None;
    }
    if let Some(hit) = PHYSICAL_FINGERPRINT_CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|entry| {
                entry.token == snapshot.token
                    && entry.session_epoch == snapshot.session_epoch
                    && entry.doc_revision == snapshot.document.revision
                    && entry.scene_revision == snapshot.scene.revision
                    && entry.scope.same_location(scope)
                    && entry
                        .doc_weak
                        .upgrade()
                        .is_some_and(|arc| Arc::ptr_eq(&arc, &snapshot.document))
                    && entry
                        .scene_weak
                        .upgrade()
                        .is_some_and(|arc| Arc::ptr_eq(&arc, &snapshot.scene))
            })
            .map(|entry| entry.value)
    }) {
        return hit;
    }
    #[cfg(test)]
    PHYSICAL_FINGERPRINT_COMPUTE_COUNT.with(|count| count.set(count.get().saturating_add(1)));

    // A render can ask for a rebind before the accepted worker resolves. Keep the
    // prior scene and retry after delivery instead of synchronously resolving linked supports.
    #[cfg(target_arch = "wasm32")]
    let inputs = crate::captured_case::try_effective_inputs_cached(snapshot, scope)?;
    #[cfg(not(target_arch = "wasm32"))]
    let inputs = crate::captured_case::effective_inputs_cached(snapshot, scope).ok()?;
    let computed = case_fingerprint_for_inputs(snapshot, scope, &inputs);

    PHYSICAL_FINGERPRINT_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.retain(|entry| {
            entry.doc_weak.strong_count() > 0 && entry.scene_weak.strong_count() > 0
        });
        if cache.len() >= PHYSICAL_FINGERPRINT_CACHE_CAP {
            cache.pop_front();
        }
        cache.push_back(PhysicalFingerprintCacheEntry {
            doc_weak: Arc::downgrade(&snapshot.document),
            scene_weak: Arc::downgrade(&snapshot.scene),
            token: snapshot.token,
            session_epoch: snapshot.session_epoch,
            doc_revision: snapshot.document.revision,
            scene_revision: snapshot.scene.revision,
            scope: scope.clone(),
            value: computed,
        });
    });

    computed
}

fn case_fingerprint_for_inputs(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    inputs: &MechanicalInputs,
) -> Option<[u8; 32]> {
    let document = &snapshot.document;
    let board = document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id)?;
    let part_ids = inputs
        .parts
        .iter()
        .map(|part| part.id.as_str())
        .collect::<BTreeSet<_>>();
    let definition_ids = inputs
        .parts
        .iter()
        .map(|part| part.definition_id.as_str())
        .collect::<BTreeSet<_>>();
    let definitions = document
        .definitions
        .iter()
        .filter(|definition| definition_ids.contains(definition.id.as_str()))
        .collect::<Vec<_>>();
    let terminal_names = definitions
        .iter()
        .map(|definition| {
            (
                definition.id.as_str(),
                definition
                    .terminals
                    .keys()
                    .cloned()
                    .collect::<BTreeSet<_>>(),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    // Strip electrical-only metadata (nets, terminal names, references, labels)
    // from typed clones while keeping all physical/enclosure fields structural so
    // new IR fields invalidate automatically without a JSON allowlist.
    let physical_parts = inputs
        .parts
        .iter()
        .map(|part| {
            let mut stripped = part.clone();
            stripped.reference.clear();
            stripped.anchor = None;
            stripped.locked = None;
            stripped.properties = None;
            if let Some(params) = stripped.generator_parameters.as_mut() {
                strip_electrical_parameters(
                    params,
                    terminal_names.get(part.definition_id.as_str()),
                );
            }
            stripped
        })
        .collect::<Vec<_>>();
    let physical_definitions = definitions
        .iter()
        .map(|definition| {
            let mut stripped = (*definition).clone();
            stripped.name.clear();
            stripped.terminals.clear();
            stripped.matrix_terminals = None;
            stripped.envelope_notice = None;
            for pad in &mut stripped.pads {
                pad.net_id = None;
            }
            if let Some(generator) = stripped.generator.as_mut() {
                strip_electrical_parameters(
                    &mut generator.parameters,
                    terminal_names.get(definition.id.as_str()),
                );
            }
            stripped
        })
        .collect::<Vec<_>>();

    let board_references = document
        .board_references
        .iter()
        .filter(|reference| reference.board_id == scope.board_id)
        .collect::<Vec<_>>();
    let asset_ids = board_references
        .iter()
        .flat_map(|reference| {
            std::iter::once(&reference.asset_id).chain(reference.model_assets.values())
        })
        .chain(definitions.iter().flat_map(|definition| {
            definition
                .models
                .iter()
                .flatten()
                .map(|model| &model.asset_id)
        }))
        .collect::<BTreeSet<_>>();
    let assets = document
        .assets
        .iter()
        .filter(|asset| asset_ids.contains(&asset.id))
        .map(|asset| (&asset.id, &asset.sha256, &asset.media_type))
        .collect::<Vec<_>>();

    let flipped = scope.instance_id.as_deref().and_then(|instance_id| {
        document
            .hardware
            .as_ref()?
            .instance(instance_id)
            .map(|instance| instance.flipped)
    });
    let transforms = snapshot
        .scene
        .transforms
        .iter()
        .filter(|transform| part_ids.contains(transform.id.as_str()))
        .collect::<Vec<_>>();

    let fingerprint = json!({
        "documentId": document.id,
        "boardId": scope.board_id,
        "instanceId": scope.instance_id,
        "flipped": flipped,
        "thickness": board.thickness,
        "configuration": inputs.configuration,
        "parts": physical_parts,
        "definitions": physical_definitions,
        "boardContours": inputs.board_contours,
        "gasketSupports": inputs.gasket_supports,
        "boardReferences": board_references,
        "assets": assets,
        "transforms": transforms,
        "modules": document.modules,
        "moduleDefinitions": document.module_definitions,
    });
    content_fingerprint(&fingerprint)
}

fn strip_electrical_parameters(
    parameters: &mut std::collections::BTreeMap<String, serde_json::Value>,
    terminals: Option<&BTreeSet<String>>,
) {
    parameters.retain(|key, parameter| {
        let terminal = terminals.is_some_and(|terminals| terminals.contains(key));
        let net = parameter
            .get("type")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|kind| kind == "net");
        !terminal && !net
    });
}

impl AutomaticCaseGeneration {
    pub fn new() -> Self {
        Self {
            enabled: true,
            ..Self::default()
        }
    }

    pub fn debounce_delay_ms(has_prior_scene_for_scope: bool) -> u32 {
        if has_prior_scene_for_scope {
            AUTO_GENERATION_DEBOUNCE_MS
        } else {
            0
        }
    }

    /// Invalidate a pending timer without dirtying subscribers to generation state.
    pub fn supersede_pending(&self) -> u64 {
        let sequence = self.debounce_sequence.get().wrapping_add(1);
        self.debounce_sequence.set(sequence);
        sequence
    }

    pub fn is_pending(&self, sequence: u64) -> bool {
        self.debounce_sequence.get() == sequence
    }

    /// Read-only check matching [`Self::observe`], so callers can peek before
    /// taking a reactive write lock on the containing signal.
    ///
    /// This is the can-start-generation gate: it decides whether a build may
    /// actually dispatch right now. It is distinct from mechanical-settings
    /// readiness (`generation_ready` on `MechanicalSettingsState`, which only
    /// says the resolved settings admit a build) — both must hold before
    /// [`Self::observe`] records an attempt.
    pub fn should_observe(
        &self,
        owner: Option<&CaseGenerationOwner>,
        eligible: bool,
        has_reusable_result: bool,
        busy: bool,
    ) -> bool {
        if !self.enabled || !eligible || has_reusable_result || busy {
            return false;
        }
        let Some(owner) = owner else {
            return false;
        };
        self.attempted.as_ref() != Some(owner)
    }

    pub fn observe(
        &mut self,
        owner: Option<CaseGenerationOwner>,
        eligible: bool,
        has_reusable_result: bool,
        busy: bool,
    ) -> bool {
        if !self.should_observe(owner.as_ref(), eligible, has_reusable_result, busy) {
            return false;
        }
        self.attempted = owner;
        true
    }

    /// Let an explicit build or cancellation settle this snapshot's automatic attempt.
    pub fn record_attempt(&mut self, owner: CaseGenerationOwner) {
        self.supersede_pending();
        self.attempted = Some(owner);
    }

    pub fn clear_attempt(&mut self, owner: &CaseGenerationOwner) {
        if self.attempted.as_ref() == Some(owner) {
            self.attempted = None;
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.supersede_pending();
        self.enabled = enabled;
        if !enabled {
            self.attempted = None;
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }
}

pub fn may_rebind_completed_case_result(
    fidelity: CaseSceneFidelity,
    scene_scope: &Scope,
    scene_token: SnapshotToken,
    scene_fingerprint: Option<[u8; 32]>,
    current_scope: &Scope,
    current_token: SnapshotToken,
    current_fingerprint: Option<[u8; 32]>,
) -> bool {
    fidelity == CaseSceneFidelity::Exact
        && scene_scope.same_location(current_scope)
        && scene_token != current_token
        && scene_fingerprint.is_some()
        && scene_fingerprint == current_fingerprint
}

pub fn same_owner_completed_scene_for_display(
    fidelity: CaseSceneFidelity,
    scene_scope: &Scope,
    current_scope: &Scope,
) -> bool {
    fidelity == CaseSceneFidelity::Exact && scene_scope.same_location(current_scope)
}

#[derive(Clone, Copy)]
pub enum CaseGeometryStatus {
    Missing,
    Previous,
    Preview,
    CurrentExact,
}

pub fn case_generation_title(
    generation: &GenerationStatus,
    geometry: CaseGeometryStatus,
) -> String {
    match generation {
        GenerationStatus::Preparing { .. } | GenerationStatus::Running { .. } => {
            "Generating case…".to_owned()
        }
        // Completed output can be rebound after Undo restores the same physical
        // inputs. The last request's terminal status then describes an older
        // edit, while strict current-owner output describes what is ready now.
        _ if matches!(geometry, CaseGeometryStatus::CurrentExact) => {
            "Exact case geometry ready.".to_owned()
        }
        GenerationStatus::Blocked { reason, .. } => format!("Case generation blocked: {reason}"),
        GenerationStatus::Failed { reason, .. } => format!("Case generation failed: {reason}"),
        GenerationStatus::Cancelled { .. } => "Case generation cancelled.".to_owned(),
        _ => match geometry {
            CaseGeometryStatus::Previous => {
                "Previous case geometry — regenerate for current changes.".to_owned()
            }
            CaseGeometryStatus::CurrentExact => "Exact case geometry ready.".to_owned(),
            CaseGeometryStatus::Preview => {
                "Case preview ready; exact assembly is still being built.".to_owned()
            }
            CaseGeometryStatus::Missing => "Generate a case from the saved keyboard.".to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::SessionEpoch;
    use boardstudio_model::model::{
        Board, BoardContours, BoardReadiness, BoardReference, ProjectDoc, Readiness, SceneDelta,
    };
    use std::sync::Arc;

    fn owner(token: u64, revision: u64) -> CaseGenerationOwner {
        CaseGenerationOwner {
            scope: Scope {
                session_epoch: SessionEpoch(2),
                scope_epoch: 0,
                document_id: "keyboard".into(),
                board_id: "left".into(),
                instance_id: Some("left-half".into()),
            },
            token: SnapshotToken(token),
            revision,
        }
    }

    #[test]
    fn case_generation_title_prefers_current_exact_geometry_then_active_work_then_blocks() {
        let job_id = boardstudio_application::JobId(3);
        let reason = "mechanical findings block case generation";
        let block = GenerationStatus::Blocked {
            job_id,
            reason: reason.into(),
        };
        let ready = case_generation_title(&block, CaseGeometryStatus::CurrentExact);
        assert!(
            !ready.contains(reason),
            "undo to reusable exact geometry supersedes a prior block"
        );
        let generating = case_generation_title(
            &GenerationStatus::Running { job_id },
            CaseGeometryStatus::CurrentExact,
        );
        assert_eq!(
            generating,
            case_generation_title(
                &GenerationStatus::Preparing { job_id },
                CaseGeometryStatus::CurrentExact,
            ),
            "preparing and running read as the same active work"
        );
        assert_ne!(generating, ready, "active work outranks ready geometry");
        for geometry in [
            CaseGeometryStatus::Missing,
            CaseGeometryStatus::Previous,
            CaseGeometryStatus::Preview,
        ] {
            assert!(
                case_generation_title(&block, geometry).contains(reason),
                "a block with no current exact geometry names its reason"
            );
        }
    }

    #[test]
    fn live_generation_starts_once_for_each_eligible_owner_and_honors_pause() {
        let first = owner(10, 4);
        let second = owner(11, 5);
        let mut state = AutomaticCaseGeneration::new();

        assert!(state.observe(Some(first.clone()), true, false, false));
        assert!(!state.observe(Some(first.clone()), true, false, false));
        assert!(!state.observe(Some(first), true, false, false));
        assert!(state.observe(Some(second), true, false, false));

        state.set_enabled(false);
        assert!(!state.observe(Some(owner(12, 6)), true, false, false));
        state.set_enabled(true);
        assert!(state.observe(Some(owner(12, 6)), true, false, false));
    }

    #[test]
    fn only_edits_with_a_completed_scene_in_scope_wait_for_debounce() {
        assert_eq!(AutomaticCaseGeneration::debounce_delay_ms(false), 0);
        assert_eq!(AutomaticCaseGeneration::debounce_delay_ms(true), 40);
    }

    #[test]
    fn ineligible_busy_or_reusable_contexts_do_not_start_generation() {
        let mut state = AutomaticCaseGeneration::new();
        let current = owner(10, 4);

        assert!(!state.observe(Some(current.clone()), false, false, false));
        assert!(!state.observe(Some(current.clone()), true, false, true));
        assert!(!state.observe(Some(current.clone()), true, true, false));
        assert!(state.observe(Some(current), true, false, false));
    }

    #[test]
    fn transient_ineligibility_does_not_retry_a_terminal_owner() {
        let current = owner(10, 4);
        let mut state = AutomaticCaseGeneration::new();

        assert!(state.observe(Some(current.clone()), true, false, false));
        assert!(!state.observe(Some(current.clone()), false, false, false));
        assert!(!state.observe(Some(current), true, false, false));
    }

    #[test]
    fn previous_geometry_is_displayable_only_in_its_original_scope() {
        let original = owner(10, 4).scope;
        let mut other_instance = original.clone();
        other_instance.instance_id = Some("right-half".into());
        assert!(same_owner_completed_scene_for_display(
            CaseSceneFidelity::Exact,
            &original,
            &original,
        ));
        assert!(!same_owner_completed_scene_for_display(
            CaseSceneFidelity::FastPreview,
            &original,
            &original,
        ));
        assert!(!same_owner_completed_scene_for_display(
            CaseSceneFidelity::Exact,
            &original,
            &other_instance,
        ));
    }

    #[test]
    fn physical_fingerprint_ignores_revision_but_tracks_board_geometry_inputs() {
        let scope = Scope {
            session_epoch: SessionEpoch(2),
            scope_epoch: 0,
            document_id: "keyboard".into(),
            board_id: "left".into(),
            instance_id: None,
        };
        let mut document = ProjectDoc::empty("keyboard", "Test");
        document.boards.push(Board {
            id: "left".into(),
            name: "Left".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        let scene = |revision| SceneDelta {
            module_scenes: vec![],
            revision,
            transaction_id: format!("revision-{revision}"),
            changed_ids: vec![],
            transforms: vec![],
            matrix_scenes: vec![],
            contours: vec![],
            board_contours: vec![BoardContours {
                board_id: "left".into(),
                contours: vec![],
            }],
            board_readiness: vec![BoardReadiness {
                board_id: "left".into(),
                outline: true,
                pcb: true,
                case_ready: true,
            }],
            board_outline_scenes: vec![],
            finding_markers: vec![],
            findings: vec![],
            readiness: Readiness {
                layout: true,
                outline: true,
                pcb: true,
                case_ready: true,
            },
        };
        let target = MechanicalTarget::Board {
            board_id: scope.board_id.clone(),
        };
        let fingerprint = |document: &ProjectDoc, revision| {
            let snapshot = AcceptedSnapshot {
                token: SnapshotToken(7),
                session_epoch: scope.session_epoch,
                document: Arc::new(document.clone()),
                scene: Arc::new(scene(revision)),
            };
            let inputs =
                effective_inputs(&snapshot.document, &snapshot.scene.board_contours, &target)
                    .unwrap();
            case_fingerprint_for_inputs(&snapshot, &scope, &inputs).unwrap()
        };
        let original = fingerprint(&document, 4);
        assert_eq!(
            original,
            fingerprint(&document, 4),
            "the fingerprint is deterministic"
        );
        document.revision = 5;
        document.name = "Renamed without physical change".into();
        let next_revision = fingerprint(&document, 5);
        assert_eq!(original, next_revision);

        document.boards[0].thickness = 1.2;
        let changed_geometry = fingerprint(&document, 5);
        assert_ne!(original, changed_geometry);

        use boardstudio_model::model::{Asset, Pose2, Vec2};
        document.board_references.push(BoardReference {
            id: "imported-pcb".into(),
            board_id: scope.board_id.clone(),
            asset_id: "pcb-source".into(),
            enabled: true,
            pose: Pose2 {
                at: Vec2::default(),
                rotation: 0.0,
            },
            elevation: 0.0,
            model_assets: Default::default(),
        });
        document.assets.push(Asset {
            id: "pcb-source".into(),
            name: "source.kicad_pcb".into(),
            media_type: "application/vnd.kicad.pcb".into(),
            sha256: "0".repeat(64),
            license: None,
            source: None,
        });
        let imported = fingerprint(&document, 5);
        assert_ne!(changed_geometry, imported);
        document.assets[0].sha256 = "1".repeat(64);
        assert_ne!(imported, fingerprint(&document, 5));

        // Electrical-only edits (references, pad nets, terminal/net generator params)
        // must keep the Case fingerprint stable while enclosure IR changes invalidate it.
        use boardstudio_model::model::{
            Pad, PadShape, Part, PartDefinition, PartGenerator, PartKind, Side,
        };
        let mut def_params = std::collections::BTreeMap::new();
        def_params.insert("from".into(), json!({ "type": "net", "value": "ROW0" }));
        def_params.insert("width".into(), json!(14.0));
        let mut terminals = std::collections::BTreeMap::new();
        terminals.insert("pin_a".into(), vec!["1".into()]);
        document.definitions.push(PartDefinition {
            hardware_profile: None,
            input_profile: None,
            id: "sw-def".into(),
            name: "Switch".into(),
            kind: PartKind::Switch,
            keycap: None,
            envelope_source: None,
            kicad_source: None,
            terminals,
            matrix_terminals: None,
            envelope_notice: None,
            courtyard: vec![],
            pads: vec![Pad {
                id: "p1".into(),
                number: "1".into(),
                at: Vec2::default(),
                size: Vec2 { x: 1.0, y: 1.0 },
                shape: PadShape::Circle,
                drill: Some(1.0),
                plated: Some(true),
                side: Some(Side::Front),
                rotation: None,
                net_id: Some("NET1".into()),
            }],
            models: None,
            generator: Some(PartGenerator {
                source: "ceoloide/switch_mx".into(),
                version: "1".into(),
                parameters: def_params,
            }),
            mechanical_profile: None,
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
        });
        let mut part_params = std::collections::BTreeMap::new();
        part_params.insert("pin_a".into(), json!("ROW0"));
        part_params.insert("from".into(), json!({ "type": "net", "value": "ROW0" }));
        document.parts.push(Part {
            keycap: None,
            outline: None,
            id: "sw-1".into(),
            definition_id: "sw-def".into(),
            reference: "SW1".into(),
            pose: Pose2 {
                at: Vec2 { x: 10.0, y: 10.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            anchor: None,
            locked: None,
            properties: None,
            generator_parameters: Some(part_params),
        });
        document.boards[0].part_ids.push("sw-1".into());
        let with_switch = fingerprint(&document, 5);

        document.parts[0].reference = "SW99".into();
        document.parts[0]
            .generator_parameters
            .as_mut()
            .unwrap()
            .insert("pin_a".into(), json!("ROW7"));
        document.definitions[0].pads[0].net_id = Some("NET2".into());
        document.definitions[0].name = "Renamed switch".into();
        assert_eq!(
            with_switch,
            fingerprint(&document, 5),
            "electrical-only edits must not invalidate exact Case results"
        );
    }

    #[test]
    fn physical_fingerprint_tracks_max_height_underside_purpose_and_input_profile() {
        use boardstudio_model::model::{
            InputProfile, MechanicalPartProfile, ObstaclePurpose, PartDefinition, PartKind,
            PressContacts,
        };
        let scope = Scope {
            session_epoch: SessionEpoch(2),
            scope_epoch: 0,
            document_id: "keyboard".into(),
            board_id: "left".into(),
            instance_id: None,
        };
        let mut document = ProjectDoc::empty("keyboard", "Test");
        document.boards.push(Board {
            id: "left".into(),
            name: "Left".into(),
            outline_ids: vec![],
            part_ids: vec!["p1".into()],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        document.definitions.push(PartDefinition {
            hardware_profile: None,
            input_profile: None,
            id: "part-def".into(),
            name: "Part".into(),
            kind: PartKind::Passive,
            keycap: None,
            envelope_source: None,
            kicad_source: None,
            terminals: Default::default(),
            matrix_terminals: None,
            envelope_notice: None,
            courtyard: vec![],
            pads: vec![],
            models: None,
            generator: None,
            mechanical_profile: Some(MechanicalPartProfile {
                definition_id: "part-def".into(),
                source: "test".into(),
                source_geometry: None,
                switch_family: None,
                socket: None,
                socket_layout: None,
                plate_to_pcb: 3.5,
                supported_thickness: None,
                cutouts: vec![],
                pcb_holes: None,
                openings: None,
                clearances: None,
                clearance_volumes: None,
                underside_purpose: None,
            }),
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
        });
        document.parts.push(boardstudio_model::model::Part {
            id: "p1".into(),
            definition_id: "part-def".into(),
            reference: "U1".into(),
            pose: boardstudio_model::model::Pose2 {
                at: boardstudio_model::model::Vec2 { x: 10.0, y: 10.0 },
                rotation: 0.0,
            },
            side: boardstudio_model::model::Side::Front,
            keycap: None,
            outline: None,
            anchor: None,
            locked: None,
            properties: None,
            generator_parameters: None,
        });
        let target = MechanicalTarget::Board {
            board_id: "left".into(),
        };
        let fp = |doc: &ProjectDoc| {
            let snapshot = AcceptedSnapshot {
                token: SnapshotToken(7),
                session_epoch: scope.session_epoch,
                document: Arc::new(doc.clone()),
                scene: Arc::new(SceneDelta {
                    module_scenes: vec![],
                    revision: doc.revision,
                    transaction_id: "rev-1".into(),
                    changed_ids: vec![],
                    transforms: vec![],
                    matrix_scenes: vec![],
                    contours: vec![],
                    board_contours: vec![BoardContours {
                        board_id: "left".into(),
                        contours: vec![],
                    }],
                    board_readiness: vec![BoardReadiness {
                        board_id: "left".into(),
                        outline: true,
                        pcb: true,
                        case_ready: true,
                    }],
                    board_outline_scenes: vec![],
                    finding_markers: vec![],
                    findings: vec![],
                    readiness: Readiness {
                        layout: true,
                        outline: true,
                        pcb: true,
                        case_ready: true,
                    },
                }),
            };
            let inputs =
                effective_inputs(&snapshot.document, &snapshot.scene.board_contours, &target)
                    .unwrap();
            case_fingerprint_for_inputs(&snapshot, &scope, &inputs).unwrap()
        };
        let base = fp(&document);
        let mut with_cap = document.clone();
        let mut cfg =
            boardstudio_core_mechanical::mechanical::edit::default_configuration(&document, "left")
                .unwrap();
        cfg.exterior_profile.max_height_mm = Some(19.5);
        with_cap.mechanical = Some(cfg);
        assert_ne!(base, fp(&with_cap), "max_height_mm must change fingerprint");

        let mut with_purpose = document.clone();
        with_purpose.definitions[0]
            .mechanical_profile
            .as_mut()
            .unwrap()
            .underside_purpose = Some(ObstaclePurpose::Protected);
        assert_ne!(
            base,
            fp(&with_purpose),
            "underside_purpose must change fingerprint"
        );

        let mut with_input_profile = document.clone();
        with_input_profile.definitions[0].input_profile = Some(InputProfile {
            press: Some(PressContacts {
                row: "1".into(),
                column: "2".into(),
                independent: true,
            }),
            rotary: None,
        });
        assert_ne!(
            base,
            fp(&with_input_profile),
            "input_profile must change fingerprint"
        );
    }

    #[test]
    fn physical_case_fingerprint_caches_hits_and_invalidates_on_revision_scope_or_doc_change() {
        let make_scope = |board_id: &str| Scope {
            session_epoch: SessionEpoch(9),
            scope_epoch: 0,
            document_id: "cache-keyboard".into(),
            board_id: board_id.into(),
            instance_id: None,
        };
        let make_doc = |revision: u64, thickness: f64| {
            let mut document = ProjectDoc::empty("cache-keyboard", "Cache Test");
            document.revision = revision;
            document.boards.push(Board {
                id: "left".into(),
                name: "Left".into(),
                outline_ids: vec![],
                part_ids: vec![],
                net_ids: vec![],
                thickness,
                traces: vec![],
                vias: vec![],
            });
            document.boards.push(Board {
                id: "right".into(),
                name: "Right".into(),
                outline_ids: vec![],
                part_ids: vec![],
                net_ids: vec![],
                thickness: 2.0,
                traces: vec![],
                vias: vec![],
            });
            Arc::new(document)
        };
        let make_scene = |revision: u64| {
            Arc::new(SceneDelta {
                module_scenes: vec![],
                revision,
                transaction_id: format!("rev-{revision}"),
                changed_ids: vec![],
                transforms: vec![],
                matrix_scenes: vec![],
                contours: vec![],
                board_contours: vec![
                    BoardContours {
                        board_id: "left".into(),
                        contours: vec![],
                    },
                    BoardContours {
                        board_id: "right".into(),
                        contours: vec![],
                    },
                ],
                board_readiness: vec![
                    BoardReadiness {
                        board_id: "left".into(),
                        outline: true,
                        pcb: true,
                        case_ready: true,
                    },
                    BoardReadiness {
                        board_id: "right".into(),
                        outline: true,
                        pcb: true,
                        case_ready: true,
                    },
                ],
                board_outline_scenes: vec![],
                finding_markers: vec![],
                findings: vec![],
                readiness: Readiness {
                    layout: true,
                    outline: true,
                    pcb: true,
                    case_ready: true,
                },
            })
        };
        let computes = || PHYSICAL_FINGERPRINT_COMPUTE_COUNT.with(std::cell::Cell::get);

        let left_scope = make_scope("left");
        let right_scope = make_scope("right");
        let snapshot = AcceptedSnapshot {
            token: SnapshotToken(101),
            session_epoch: left_scope.session_epoch,
            document: make_doc(1, 1.6),
            scene: make_scene(1),
        };

        let start = computes();
        let first = physical_case_fingerprint(&snapshot, &left_scope).unwrap();
        assert_eq!(computes(), start + 1, "initial call populates the cache");
        let second = physical_case_fingerprint(&snapshot, &left_scope).unwrap();
        assert_eq!(first, second);
        assert_eq!(
            computes(),
            start + 1,
            "repeated call for the same accepted snapshot and scope must hit the cache"
        );

        let right_fp = physical_case_fingerprint(&snapshot, &right_scope).unwrap();
        assert_ne!(first, right_fp);
        assert_eq!(computes(), start + 2, "scope change invalidates the cache");
        assert_eq!(
            physical_case_fingerprint(&snapshot, &right_scope).unwrap(),
            right_fp
        );
        assert_eq!(computes(), start + 2, "second scope call hits the cache");

        let bumped_revision = AcceptedSnapshot {
            token: SnapshotToken(102),
            session_epoch: left_scope.session_epoch,
            document: make_doc(2, 1.6),
            scene: make_scene(2),
        };
        let rev_fp = physical_case_fingerprint(&bumped_revision, &left_scope).unwrap();
        assert_eq!(rev_fp, first);
        assert_eq!(
            computes(),
            start + 3,
            "revision/token change must recompute"
        );

        let mut edited_doc = snapshot.clone();
        Arc::make_mut(&mut edited_doc.document).boards[0].thickness = 1.2;
        let edited_fp = physical_case_fingerprint(&edited_doc, &left_scope).unwrap();
        assert_ne!(edited_fp, first);
        assert_eq!(
            computes(),
            start + 4,
            "new Arc<ProjectDoc> pointer invalidates the cache even with the same token/revision"
        );

        let mut new_scene = snapshot.clone();
        new_scene.scene = make_scene(1);
        let _ = physical_case_fingerprint(&new_scene, &left_scope).unwrap();
        assert_eq!(
            computes(),
            start + 5,
            "new Arc<SceneDelta> pointer invalidates the cache"
        );

        // Keep > capacity snapshots alive to verify the bounded ring cap.
        let kept: Vec<_> = (0..12_u64)
            .map(|idx| {
                let snap = AcceptedSnapshot {
                    token: SnapshotToken(200 + idx),
                    session_epoch: left_scope.session_epoch,
                    document: make_doc(10 + idx, 1.6),
                    scene: make_scene(10 + idx),
                };
                let _ = physical_case_fingerprint(&snap, &left_scope);
                snap
            })
            .collect();
        let len = PHYSICAL_FINGERPRINT_CACHE.with(|cache| cache.borrow().len());
        assert!(
            len <= PHYSICAL_FINGERPRINT_CACHE_CAP,
            "cache size {len} exceeded cap {PHYSICAL_FINGERPRINT_CACHE_CAP}"
        );
        drop(kept);
    }

    #[test]
    fn should_observe_matches_observe_without_mutating() {
        let mut state = AutomaticCaseGeneration::new();
        let current = owner(20, 7);
        assert!(!state.should_observe(Some(&current), false, false, false));
        assert!(!state.should_observe(Some(&current), true, true, false));
        assert!(!state.should_observe(Some(&current), true, false, true));
        assert!(state.should_observe(Some(&current), true, false, false));
        assert!(state.observe(Some(current.clone()), true, false, false));
        assert!(!state.should_observe(Some(&current), true, false, false));
    }
}

#[cfg(test)]
mod rebind_tests;
