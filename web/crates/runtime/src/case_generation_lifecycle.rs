//! Admission state for automatic Case preview generation.
//!
//! Session remains the authority for accepting a generation request. This
//! state only prevents the presentation from repeatedly dispatching the same
//! request after status notifications.
use boardstudio_application::AcceptedSnapshot;
use boardstudio_application::{GenerationStatus, Scope, SnapshotToken};
use boardstudio_core_kernel::hash::sha256_hex;
use boardstudio_model::model::{BoardReference, ProjectDoc, SceneDelta};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::rc::Rc;

#[derive(Clone)]
pub struct CadScene {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub snapshot: AcceptedSnapshot,
    pub result: boardstudio_web_host::cad_jobs::CadResult,
    pub prepared: boardstudio_model::model::PreparedCaseAssemblyIR,
    pub physical_fingerprint: Option<[u8; 32]>,
    pub mechanical: Option<boardstudio_model::model::MechanicalAssembly>,
    pub exact: bool,
    pub contours: Vec<boardstudio_model::model::Contour>,
}

pub(crate) fn current_cad_scene(
    cached: &mut Option<Rc<CadScene>>,
    current_scope: &Scope,
    accepted: &AcceptedSnapshot,
) -> Option<Rc<CadScene>> {
    let scene = cached.as_ref()?;
    if &scene.scope != current_scope {
        return None;
    }
    if scene.token != accepted.token
        && may_rebind_completed_case_result(
            scene.exact,
            &scene.scope,
            scene.token,
            scene.physical_fingerprint,
            current_scope,
            accepted.token,
            physical_case_fingerprint(accepted, current_scope),
        )
    {
        let mut rebound = (**scene).clone();
        rebound.token = accepted.token;
        rebound.snapshot = accepted.clone();
        let revision = accepted.document.revision;
        rebound.result.revision = revision;
        rebound.prepared.revision = revision;
        for body in &mut rebound.prepared.bodies {
            body.revision = revision;
        }
        if let Some(mechanical) = &mut rebound.mechanical {
            mechanical.revision = revision;
            mechanical.case.revision = revision;
            for body in &mut mechanical.case.bodies {
                body.revision = revision;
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

#[derive(Default)]
pub struct AutomaticCaseGeneration {
    enabled: bool,
    attempted: Option<CaseGenerationOwner>,
}

/// Fingerprint the committed physical inputs that determine a Case result.
/// Snapshot tokens/revisions are intentionally excluded; owner identity is checked
/// separately before a completed result can be rebound. In-flight work never uses
/// this relaxation.
pub fn physical_case_fingerprint(snapshot: &AcceptedSnapshot, scope: &Scope) -> Option<[u8; 32]> {
    if !crate::model_delivery::accepted_matches_scope(snapshot, scope) {
        return None;
    }
    let captured =
        boardstudio_web_host::cad_jobs::captured_case_inputs_cached(snapshot, scope).ok()?;
    // Flipped Case projections disable native references. The accepted PCB source and
    // its enabled state still matter to physical assembly export.
    case_fingerprint_for_inputs(
        &captured.0,
        &captured.1,
        &snapshot.document.board_references,
        scope,
    )
}

fn case_fingerprint_for_inputs(
    document: &ProjectDoc,
    scene: &SceneDelta,
    board_references: &[BoardReference],
    scope: &Scope,
) -> Option<[u8; 32]> {
    let board = document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id)?;
    let part_ids = board.part_ids.iter().cloned().collect::<BTreeSet<_>>();
    let parts = document
        .parts
        .iter()
        .filter(|part| part_ids.contains(&part.id))
        .collect::<Vec<_>>();
    let definition_ids = parts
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

    let parts = retain_fingerprint_values(
        &parts,
        &[
            "id",
            "definitionId",
            "pose",
            "side",
            "keycap",
            "outline",
            "generatorParameters",
        ],
        |part, value| {
            if let Some(parameters) = value.get_mut("generatorParameters") {
                filter_geometry_parameters(
                    parameters,
                    terminal_names.get(part.definition_id.as_str()),
                );
            }
        },
    )?;
    let board_references = board_references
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
    let definitions = retain_fingerprint_values(
        &definitions,
        &[
            "id",
            "kind",
            "pads",
            "courtyard",
            "mechanicalProfile",
            "envelopeSource",
            "hardwareProfile",
            "kicadSource",
            "models",
            "generator",
        ],
        |definition, value| {
            if let Some(generator) = value.get_mut("generator")
                && let Some(parameters) = generator.get_mut("parameters")
            {
                filter_geometry_parameters(parameters, terminal_names.get(definition.id.as_str()));
            }
        },
    )?;

    let flipped = scope.instance_id.as_deref().and_then(|instance_id| {
        document
            .hardware
            .as_ref()?
            .instances
            .iter()
            .find(|instance| instance.id == instance_id)
            .map(|instance| instance.flipped)
    });
    let contours = scene
        .board_contours
        .iter()
        .find(|contours| contours.board_id == scope.board_id)
        .map(|contours| &contours.contours)?;
    let transforms = scene
        .transforms
        .iter()
        .filter(|transform| part_ids.contains(&transform.id))
        .collect::<Vec<_>>();
    let bodies = document
        .case_bodies
        .iter()
        .filter(|body| body.board_id == scope.board_id)
        .collect::<Vec<_>>();

    let fingerprint = json!({
        "documentId": document.id,
        "boardId": scope.board_id,
        "instanceId": scope.instance_id,
        "flipped": flipped,
        "thickness": board.thickness,
        "mechanical": document.mechanical,
        "parts": parts,
        "definitions": definitions,
        "boardReferences": board_references,
        "assets": assets,
        "contours": contours,
        "transforms": transforms,
        "bodies": bodies,
        "modules": document.modules,
        "moduleDefinitions": document.module_definitions,
    });
    let bytes = serde_json::to_vec(&fingerprint).ok()?;
    let hex = sha256_hex(&bytes);
    // Keep the binary fingerprint used by CadScene and its callers.
    let mut digest = [0u8; 32];
    for (index, slot) in digest.iter_mut().enumerate() {
        let pair = hex.get(index * 2..index * 2 + 2)?;
        *slot = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(digest)
}

fn retain_fingerprint_values<T: serde::Serialize>(
    items: &[&T],
    fields: &[&str],
    filter: impl Fn(&T, &mut Value),
) -> Option<Vec<Value>> {
    items
        .iter()
        .map(|item| {
            let mut value = serde_json::to_value(item).ok()?;
            if let Value::Object(object) = &mut value {
                object.retain(|key, _| fields.contains(&key.as_str()));
            }
            filter(item, &mut value);
            Some(value)
        })
        .collect()
}

fn filter_geometry_parameters(value: &mut Value, terminals: Option<&BTreeSet<String>>) {
    if let Value::Object(parameters) = value {
        parameters.retain(|key, parameter| {
            let terminal = terminals.is_some_and(|terminals| terminals.contains(key));
            let net = parameter
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|kind| kind == "net");
            !terminal && !net
        });
    }
}

impl AutomaticCaseGeneration {
    pub fn new() -> Self {
        Self {
            enabled: true,
            attempted: None,
        }
    }

    pub fn observe(
        &mut self,
        owner: Option<CaseGenerationOwner>,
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
        if self.attempted.as_ref() == Some(&owner) {
            return false;
        }
        self.attempted = Some(owner);
        true
    }

    /// Suppress automatic restart of a manually cancelled job for this snapshot.
    pub fn record_attempt(&mut self, owner: CaseGenerationOwner) {
        self.attempted = Some(owner);
    }

    pub fn clear_attempt(&mut self, owner: &CaseGenerationOwner) {
        if self.attempted.as_ref() == Some(owner) {
            self.attempted = None;
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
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
    exact: bool,
    scene_scope: &Scope,
    scene_token: SnapshotToken,
    scene_fingerprint: Option<[u8; 32]>,
    current_scope: &Scope,
    current_token: SnapshotToken,
    current_fingerprint: Option<[u8; 32]>,
) -> bool {
    exact
        && scene_scope == current_scope
        && scene_token != current_token
        && scene_fingerprint.is_some()
        && scene_fingerprint == current_fingerprint
}

pub fn same_owner_completed_scene_for_display(
    exact: bool,
    scene_scope: &Scope,
    current_scope: &Scope,
) -> bool {
    exact && scene_scope == current_scope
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
    use boardstudio_model::model::{Board, BoardContours, BoardReadiness, Readiness};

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
        let mut state = AutomaticCaseGeneration {
            enabled: true,
            attempted: None,
        };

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
    fn ineligible_busy_or_reusable_contexts_do_not_start_generation() {
        let mut state = AutomaticCaseGeneration {
            enabled: true,
            attempted: None,
        };
        let current = owner(10, 4);

        assert!(!state.observe(Some(current.clone()), false, false, false));
        assert!(!state.observe(Some(current.clone()), true, false, true));
        assert!(!state.observe(Some(current.clone()), true, true, false));
        assert!(state.observe(Some(current), true, false, false));
    }

    #[test]
    fn transient_ineligibility_does_not_retry_a_terminal_owner() {
        let current = owner(10, 4);
        let mut state = AutomaticCaseGeneration {
            enabled: true,
            attempted: None,
        };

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
            true, &original, &original,
        ));
        assert!(!same_owner_completed_scene_for_display(
            false, &original, &original,
        ));
        assert!(!same_owner_completed_scene_for_display(
            true,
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
        let original =
            case_fingerprint_for_inputs(&document, &scene(4), &document.board_references, &scope)
                .unwrap();
        assert_eq!(
            original,
            case_fingerprint_for_inputs(&document, &scene(4), &document.board_references, &scope)
                .unwrap(),
            "the fingerprint is deterministic"
        );
        document.revision = 5;
        document.name = "Renamed without physical change".into();
        let next_revision =
            case_fingerprint_for_inputs(&document, &scene(5), &document.board_references, &scope)
                .unwrap();
        assert_eq!(original, next_revision);

        document.boards[0].thickness = 1.2;
        let changed_geometry =
            case_fingerprint_for_inputs(&document, &scene(5), &document.board_references, &scope)
                .unwrap();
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
        let fingerprint = |document: &ProjectDoc| {
            case_fingerprint_for_inputs(document, &scene(5), &document.board_references, &scope)
                .unwrap()
        };
        let imported = fingerprint(&document);
        assert_ne!(changed_geometry, imported);
        document.assets[0].sha256 = "1".repeat(64);
        assert_ne!(imported, fingerprint(&document));
    }
}

#[cfg(test)]
mod rebind_tests;
