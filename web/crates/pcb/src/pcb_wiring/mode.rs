//! Pure board-level wiring helpers and synchronous edit resolvers.
//!
//! Every resolver revalidates against the accepted document it is handed, so
//! the declarative inspector can commit plain board ids directly through
//! `Runtime::commit` without identity or settlement plumbing.
use super::{PcbWiringResolution, PcbWiringSource, WiringPlanIdentity};
use crate::runtime::Runtime;
use boardstudio_application::{AcceptedSnapshot, Durability, EditResolver, Lifecycle, Resolution};
use boardstudio_core_electronics::electrical::{self, ElectricalMode, ElectricalPlan};
use boardstudio_model::model::{EditOperation, ProjectDoc};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The accepted board plan matching `identity`; ADR-0005 `Unchanged` stays in `replace_document_resolver`.
pub(crate) fn current_plan_for(
    resolution: &PcbWiringResolution,
    identity: &WiringPlanIdentity,
) -> Option<Rc<ElectricalPlan>> {
    let PcbWiringResolution::Current {
        identity: current,
        plan,
    } = resolution
    else {
        return None;
    };
    (current == identity
        && plan.revision == identity.revision
        && plan.board_id.as_deref() == Some(identity.scope.board_id.as_str())
        && plan.instance_id.is_none())
    .then(|| plan.clone())
}

/// One electrical preview-then-resolve shared by firmware-position and pin locks.
pub(super) fn resolve_preview_plan(document: &ProjectDoc, board_id: &str) -> ElectricalPlan {
    resolve_plan_in_mode(document, board_id, board_mode(document, board_id))
}

/// Accepted document, board and mode one proposed plan was resolved for.
type ProposedPlanEntry = (Arc<ProjectDoc>, String, ElectricalMode, Rc<ElectricalPlan>);

thread_local! {
    /// The last proposed-mode plan, shared by the inspector's review gate and
    /// the Nets panel pin budget so one accepted document resolves once.
    static PROPOSED_PLAN: RefCell<Option<ProposedPlanEntry>> = const { RefCell::new(None) };
}

/// The plan `board_id` would resolve to in `mode`, keeping its controller and locks.
pub(super) fn proposed_plan(
    document: &Arc<ProjectDoc>,
    board_id: &str,
    mode: ElectricalMode,
) -> Rc<ElectricalPlan> {
    PROPOSED_PLAN.with_borrow_mut(|cache| {
        if let Some((cached, id, cached_mode, plan)) = cache.as_ref()
            && Arc::ptr_eq(cached, document)
            && id == board_id
            && *cached_mode == mode
        {
            return plan.clone();
        }
        let plan = Rc::new(resolve_plan_in_mode(document, board_id, mode));
        *cache = Some((document.clone(), board_id.to_owned(), mode, plan.clone()));
        plan
    })
}

fn resolve_plan_in_mode(
    document: &ProjectDoc,
    board_id: &str,
    mode: ElectricalMode,
) -> ElectricalPlan {
    use boardstudio_core_electronics::electrical::{ElectricalPlanRequest, resolve};

    let configuration = document.hardware.as_ref().and_then(|hardware| {
        hardware
            .boards
            .iter()
            .find(|item| item.board_id == board_id)
    });
    resolve(ElectricalPlanRequest {
        document: document.clone(),
        instance_id: None,
        mode,
        locks: configuration.map_or_else(Default::default, |item| item.locks.clone()),
        controller_profile: None,
        board_id: Some(board_id.to_owned()),
        controller_part_id: configuration.and_then(|item| item.controller_part_id.clone()),
    })
}

/// The board's accepted wiring mode; a board without configuration is a matrix.
pub(super) fn board_mode(document: &ProjectDoc, board_id: &str) -> ElectricalMode {
    document
        .hardware
        .as_ref()
        .and_then(|hardware| {
            hardware
                .boards
                .iter()
                .find(|configuration| configuration.board_id == board_id)
        })
        .map_or(ElectricalMode::Matrix, |configuration| configuration.mode)
}

type DocumentEdit = Box<dyn Fn(&AcceptedSnapshot, &mut ProjectDoc) -> Result<Vec<String>, String>>;

/// The shared `ReplaceDocument` resolver for board-wiring edits: clone the
/// accepted document, apply `edit` (submit targets or retire reason), resolve
/// `Unchanged` when the clone still equals the accepted document (ADR-0005).
pub(super) fn replace_document_resolver(
    name: &'static str,
    edit: impl Fn(&AcceptedSnapshot, &mut ProjectDoc) -> Result<Vec<String>, String> + 'static,
) -> EditResolver {
    replace_document_resolver_boxed(name, Box::new(edit))
}

fn replace_document_resolver_boxed(name: &'static str, edit: DocumentEdit) -> EditResolver {
    EditResolver::new(name, move |accepted: &AcceptedSnapshot| {
        let mut replacement = accepted.document.as_ref().clone();
        match edit(accepted, &mut replacement) {
            Err(reason) => Resolution::Retire(reason),
            Ok(_) if replacement == *accepted.document => Resolution::Unchanged,
            Ok(target_ids) => Resolution::submit(
                target_ids,
                EditOperation::ReplaceDocument {
                    document: Box::new(replacement),
                },
            ),
        }
    })
}

pub(super) fn mode_resolver(board_id: String, mode: ElectricalMode) -> EditResolver {
    EditResolver::new("pcb-wiring-mode", move |accepted: &AcceptedSnapshot| {
        if !accepted
            .document
            .boards
            .iter()
            .any(|board| board.id == board_id)
        {
            return Resolution::Retire("The board was deleted.".into());
        }
        if board_mode(&accepted.document, &board_id) == mode {
            return Resolution::Unchanged;
        }
        Resolution::submit(
            vec![board_id.clone()],
            EditOperation::SetWiringMode {
                board_id: board_id.clone(),
                mode,
            },
        )
    })
}

/// The plan an Apply click may use: current for the board's accepted mode and,
/// unless releasing reviewed connections, free of error diagnostics.
pub(super) fn apply_plan(
    source: &PcbWiringSource,
    resolution: &PcbWiringResolution,
    release: bool,
) -> Option<Rc<ElectricalPlan>> {
    current_plan_for(resolution, &source.identity).filter(|plan| {
        plan.mode == board_mode(&source.document, &source.identity.scope.board_id)
            && (release
                || !plan
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.severity == "error"))
    })
}

pub(super) fn apply_resolver(
    board_id: String,
    plan: ElectricalPlan,
    review: Option<super::connections::ExistingConnectionReview>,
) -> EditResolver {
    replace_document_resolver("pcb-wiring-apply", move |accepted, replacement| {
        if !replacement.boards.iter().any(|board| board.id == board_id) {
            return Err("The board was deleted.".into());
        }
        if plan
            .controller_part_id
            .as_ref()
            .is_some_and(|id| !replacement.parts.iter().any(|part| &part.id == id))
            || plan
                .nets
                .iter()
                .flat_map(|net| &net.pins)
                .any(|pin| !replacement.parts.iter().any(|part| part.id == pin.part_id))
        {
            return Err(
                "A part used by this wiring plan was deleted. Resolve the plan again.".into(),
            );
        }
        if board_mode(&accepted.document, &board_id) != plan.mode {
            return Err("The board wiring mode changed. Resolve the plan again.".into());
        }
        if let Some(review) = &review {
            if review
                .nets
                .iter()
                .any(|reviewed| !replacement.nets.iter().any(|net| net.id == reviewed.id))
            {
                return Err("A reviewed connection net was deleted.".into());
            }
            *replacement =
                super::connections::release_reviewed_connections(&accepted.document, review);
        } else {
            let mut plan = plan.clone();
            plan.revision = accepted.document.revision;
            electrical::materialize(replacement, &plan)?;
        }
        Ok(vec![board_id.clone()])
    })
}

/// The accepted snapshot while the editor is Ready, durable (Saved/Saving) and
/// free of gestures and display previews — the shared liveness floor for every
/// scoped PCB action owner.
pub fn ready_snapshot(runtime: &Runtime) -> Option<AcceptedSnapshot> {
    runtime.with_model(|model| {
        if model.lifecycle != Lifecycle::Ready
            || model.gesture.is_some()
            || model.display_preview.is_some()
            || !matches!(
                model.durability,
                Durability::Saved { .. } | Durability::Saving { .. }
            )
        {
            return None;
        }
        model.accepted.clone()
    })
}

pub(super) fn pcb_source(runtime: &Runtime) -> Option<(AcceptedSnapshot, PcbWiringSource)> {
    let snapshot = ready_snapshot(runtime)?;
    let scope = runtime.scope()?;
    let source = runtime.with_model(|model| {
        if model.active_board_id != scope.board_id || model.active_instance_id != scope.instance_id
        {
            return None;
        }
        PcbWiringSource::new(
            &snapshot,
            &scope.with_board_only(),
            &scope,
            model.selected_part_ids.first().map(String::as_str),
        )
    })?;
    Some((snapshot, source))
}

#[cfg(test)]
pub(super) mod test_support {
    use boardstudio_application::{AcceptedSnapshot, Scope, SessionEpoch, SnapshotToken};
    use boardstudio_core_electronics::electrical::ElectricalPlan;
    use boardstudio_model::model::{Board, ProjectDoc, SceneDelta};
    use std::sync::Arc;

    pub(in crate::pcb_wiring) const BOARD: &str = "left";

    pub(in crate::pcb_wiring) fn document() -> ProjectDoc {
        let mut document = ProjectDoc::empty("wiring", "Wiring");
        document.boards.push(Board {
            id: BOARD.into(),
            name: "Left".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        document
    }

    pub(in crate::pcb_wiring) fn scope() -> Scope {
        Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "wiring".into(),
            board_id: BOARD.into(),
            instance_id: None,
        }
    }

    pub(in crate::pcb_wiring) fn snapshot(document: ProjectDoc) -> AcceptedSnapshot {
        let scene: SceneDelta = serde_json::from_value(serde_json::json!({
            "revision": document.revision, "transactionId": "wiring", "changedIds": [],
            "transforms": [], "matrixScenes": [], "contours": [], "boardContours": [],
            "boardReadiness": [], "findings": [],
            "readiness": {"layout": true, "outline": false, "pcb": false, "case": false}
        }))
        .expect("scene delta fixture");
        AcceptedSnapshot {
            session_epoch: SessionEpoch(1),
            token: SnapshotToken(1),
            document: Arc::new(document),
            scene: Arc::new(scene),
        }
    }

    /// A current matrix plan for `BOARD` carrying the given diagnostic severities.
    pub(in crate::pcb_wiring) fn plan(severities: &[&str]) -> ElectricalPlan {
        let diagnostics: Vec<_> = severities
            .iter()
            .map(|severity| {
                serde_json::json!({
                    "code": "fixture", "severity": severity, "message": "fixture", "keyId": null
                })
            })
            .collect();
        serde_json::from_value(serde_json::json!({
            "mode": "matrix", "boardId": BOARD, "revision": 0, "assignments": [],
            "rowPins": ["P0"], "columnPins": ["P1"], "freePins": ["P2"],
            "diagnostics": diagnostics, "fingerprint": "", "nets": [], "diodeDirection": "",
            "jumpers": [], "moduleAliases": {}, "peripherals": [], "peripheralPins": {},
            "peripheralTerminals": {}
        }))
        .expect("plan fixture")
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{BOARD, document, plan, scope, snapshot};
    use super::*;
    use boardstudio_model::model::ElectricalBoardConfiguration;

    #[test]
    fn mode_resolver_retires_deleted_boards_skips_no_ops_and_submits_changes() {
        let accepted = snapshot(document());
        assert!(matches!(
            mode_resolver("gone".into(), ElectricalMode::Direct).resolve(&accepted),
            Resolution::Retire(_)
        ));
        // ADR-0005: the board is already a matrix, so the edit settles Unchanged.
        assert!(matches!(
            mode_resolver(BOARD.into(), ElectricalMode::Matrix).resolve(&accepted),
            Resolution::Unchanged
        ));
        let Resolution::Submit(command) =
            mode_resolver(BOARD.into(), ElectricalMode::Direct).resolve(&accepted)
        else {
            panic!("a real mode change submits");
        };
        assert_eq!(command.target_ids, [BOARD]);
        assert!(matches!(
            command.operation,
            EditOperation::SetWiringMode {
                mode: ElectricalMode::Direct,
                ..
            }
        ));

        let mut configured = document();
        configured.hardware = Some(Default::default());
        configured
            .hardware
            .as_mut()
            .unwrap()
            .boards
            .push(ElectricalBoardConfiguration {
                board_id: BOARD.into(),
                mode: ElectricalMode::Direct,
                ..Default::default()
            });
        assert!(matches!(
            mode_resolver(BOARD.into(), ElectricalMode::Direct).resolve(&snapshot(configured)),
            Resolution::Unchanged
        ));
    }

    #[test]
    fn apply_plan_blocks_error_diagnostics_unless_releasing_reviewed_connections() {
        let accepted = snapshot(document());
        let source = PcbWiringSource::new(&accepted, &scope(), &scope(), None)
            .expect("the board is in scope");
        let current = |severities: &[&str]| PcbWiringResolution::Current {
            identity: source.identity.clone(),
            plan: Rc::new(plan(severities)),
        };

        assert!(apply_plan(&source, &current(&["warning"]), false).is_some());
        assert!(
            apply_plan(&source, &current(&["warning", "error"]), false).is_none(),
            "an error diagnostic blocks Apply"
        );
        assert!(
            apply_plan(&source, &current(&["error"]), true).is_some(),
            "releasing reviewed connections ignores plan errors"
        );
        assert!(
            apply_plan(&source, &PcbWiringResolution::Idle, false).is_none(),
            "a plan that is not current for this source never applies"
        );
    }
}
