//! Shared setup-guide stage, readiness, reveal, and project-creation settlement rules.
use boardstudio_model::{
    electrical::ElectricalPlan,
    model::{Board, PartKind, ProjectDoc, SceneDelta, Severity},
};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupGuideStage {
    Project,
    Layout,
    Wiring,
    Case,
    Review,
}

impl SetupGuideStage {
    pub fn as_storage(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Layout => "layout",
            Self::Wiring => "wiring",
            Self::Case => "case",
            Self::Review => "review",
        }
    }

    pub fn from_storage(value: &str) -> Self {
        match value {
            "layout" => Self::Layout,
            "wiring" => Self::Wiring,
            "case" | "review" => Self::Case,
            _ => Self::Project,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupGuidePreferences {
    pub project_id: String,
    pub open: bool,
    pub current_stage: SetupGuideStage,
}

/// Project-scoped signal wrapper so PCB, Layout, and Workspaces read guide
/// preferences from Dioxus context without cross-workspace crate edges.
#[derive(Clone, Copy)]
pub struct SetupGuidePreferencesSignal(pub dioxus::prelude::Signal<Option<SetupGuidePreferences>>);

/// Shared Setup Guide wiring auto-materialization error read by the Wiring step picker.
#[derive(Clone, Copy)]
pub struct SetupWiringError(pub dioxus::prelude::Signal<Option<String>>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuideReveal {
    Guide,
    Settings,
}

/// The panel tab a guide reveal targets. Compact and desktop viewports share
/// the single panel signal, so pin-vs-set differences collapsed away.
pub fn panel_reveal(intent: GuideReveal) -> crate::state::PanelSide {
    match intent {
        GuideReveal::Guide => crate::state::PanelSide::Objects,
        GuideReveal::Settings => crate::state::PanelSide::Inspector,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CreationSettlement {
    Wait,
    Reveal,
    Retire,
}

/// Called only after this creation's exact Completed outcome has arrived.
pub fn creation_settlement(
    project_id: &str,
    accepted_project_id: Option<&str>,
    saved_and_ready: bool,
) -> CreationSettlement {
    let Some(accepted_project_id) = accepted_project_id else {
        return CreationSettlement::Retire;
    };
    if accepted_project_id != project_id {
        CreationSettlement::Retire
    } else if saved_and_ready {
        CreationSettlement::Reveal
    } else {
        CreationSettlement::Wait
    }
}

fn guide_board<'a>(document: &'a ProjectDoc, board_id: &str) -> Option<&'a Board> {
    document.boards.iter().find(|board| board.id == board_id)
}

fn hardware_board_configured(document: &ProjectDoc, board_id: &str) -> bool {
    document.hardware.as_ref().is_some_and(|hardware| {
        hardware
            .boards
            .iter()
            .any(|entry| entry.board_id == board_id)
            || hardware
                .instances
                .iter()
                .any(|instance| instance.board_id == board_id)
    })
}

pub fn stage_readiness(
    document: &ProjectDoc,
    board_id: &str,
    scene: &SceneDelta,
    wiring_plan: Option<&ElectricalPlan>,
) -> [bool; 5] {
    let board = guide_board(document, board_id);
    let board_parts = board.map(|board| &board.part_ids[..]).unwrap_or_default();
    let matrices: Vec<_> = document
        .matrices
        .iter()
        .filter(|matrix| {
            matrix.board_id.as_deref() == Some(board_id)
                || (matrix.board_id.is_none()
                    && matrix
                        .part_ids
                        .iter()
                        .any(|part_id| board_parts.contains(part_id)))
        })
        .collect();
    let enabled_cells = matrices.iter().fold(0_u64, |count, matrix| {
        let total = u64::from(matrix.rows) * u64::from(matrix.columns);
        let disabled = matrix
            .cells
            .iter()
            .filter(|cell| !cell.enabled && cell.row < matrix.rows && cell.column < matrix.columns)
            .map(|cell| (cell.row, cell.column))
            .collect::<BTreeSet<_>>()
            .len() as u64;
        count + total.saturating_sub(disabled)
    });
    let matrix_part_ids = matrices
        .iter()
        .flat_map(|matrix| matrix.part_ids.iter().cloned())
        .collect::<BTreeSet<_>>();
    let standalone_keys = document
        .parts
        .iter()
        .filter(|part| {
            board_parts.contains(&part.id)
                && !matrix_part_ids.contains(&part.id)
                && document.definitions.iter().any(|definition| {
                    definition.id == part.definition_id && definition.kind == PartKind::Switch
                })
        })
        .count() as u64;
    let key_count = enabled_cells + standalone_keys;
    let mut guide_targets = BTreeSet::from([document.id.clone(), board_id.to_owned()]);
    guide_targets.extend(board_parts.iter().cloned());
    if let Some(board) = board {
        guide_targets.extend(board.outline_ids.iter().cloned());
    }
    guide_targets.extend(matrices.iter().map(|matrix| matrix.id.clone()));
    let layout_error_count = scene
        .findings
        .iter()
        .filter(|finding| {
            finding.severity == Severity::Error
                && (finding.target_ids.is_empty()
                    || finding
                        .target_ids
                        .iter()
                        .any(|target| guide_targets.contains(target)))
        })
        .count();
    let project_ready = board.is_some() && hardware_board_configured(document, board_id);
    let layout_ready = board.is_some()
        && key_count > 0
        && (standalone_keys > 0
            || matrix_part_ids
                .iter()
                .any(|part_id| board_parts.contains(part_id)))
        && layout_error_count == 0;
    let wiring_current = wiring_plan.is_some_and(|plan| {
        plan.board_id.as_deref() == Some(board_id)
            && plan.revision == document.revision
            && plan.instance_id.is_none()
    });
    let wiring_ready = wiring_plan.is_some_and(|plan| {
        plan.diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != "error")
    });
    let wiring_applied = wiring_plan.is_some_and(|plan| {
        let Some(board) = document.boards.iter().find(|board| board.id == board_id) else {
            return false;
        };
        let Some(configuration) = document.hardware.as_ref().and_then(|hardware| {
            hardware
                .boards
                .iter()
                .find(|configuration| configuration.board_id == board_id)
        }) else {
            return false;
        };
        let prefix = format!("generated/electrical/{board_id}/");
        let current_nets = document
            .nets
            .iter()
            .filter(|net| net.id.starts_with(&prefix))
            .collect::<Vec<_>>();
        plan.revision == document.revision
            && current_nets.len() == plan.nets.len()
            && configuration.mode == plan.mode
            && configuration.controller_part_id == plan.controller_part_id
            && plan
                .nets
                .iter()
                .all(|net| current_nets.contains(&net) && board.net_ids.contains(&net.id))
    });
    let wiring_stage_ready = wiring_current && wiring_ready && wiring_applied;
    let authored_bodies = document
        .case_bodies
        .iter()
        .any(|body| body.board_id == board_id);
    let stored_stack = document
        .mechanical
        .as_ref()
        .is_some_and(|config| config.board_id == board_id);
    let configured = stored_stack || (!document.mechanical_disabled && !authored_bodies);
    let case_ready = if configured {
        scene
            .board_readiness
            .iter()
            .any(|readiness| readiness.board_id == board_id && readiness.case_ready)
    } else {
        boardstudio_model::case_readiness::authored_case_geometry_ready(document, scene, board_id)
    };
    let review_ready = board.is_some()
        && layout_ready
        && wiring_stage_ready
        && (!(configured || authored_bodies) || case_ready);

    [
        project_ready,
        layout_ready,
        wiring_stage_ready,
        case_ready,
        review_ready,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_or_superseded_completed_creation_releases_the_pending_slot() {
        assert_eq!(
            creation_settlement("new", None, false),
            CreationSettlement::Retire
        );
        assert_eq!(
            creation_settlement("new", Some("other"), true),
            CreationSettlement::Retire
        );
        assert_eq!(
            creation_settlement("new", Some("new"), false),
            CreationSettlement::Wait
        );
        assert_eq!(
            creation_settlement("new", Some("new"), true),
            CreationSettlement::Reveal
        );
    }

    fn readiness(document: &ProjectDoc, scene: &SceneDelta) -> [bool; 5] {
        stage_readiness(document, "b", scene, None)
    }

    #[test]
    fn setup_reveal_targets_one_panel_tab() {
        use crate::state::PanelSide;
        assert_eq!(panel_reveal(GuideReveal::Guide), PanelSide::Objects);
        assert_eq!(panel_reveal(GuideReveal::Settings), PanelSide::Inspector);
    }

    #[test]
    fn stage_readiness_advances_from_project_to_layout_and_case_and_regresses_on_errors() {
        use boardstudio_model::model::{
            BoardReadiness, ElectricalBoardConfiguration, Finding, HardwareConfiguration,
            Scope as FindingScope,
        };
        use boardstudio_web_runtime::test_support::{TestDoc, empty_scene};

        let mut scene = (*empty_scene(0)).clone();
        assert_eq!(
            readiness(&TestDoc::new("d").build(), &scene),
            [false; 5],
            "no board yet"
        );

        let mut document = TestDoc::new("d").board("b", &["k"]).build();
        assert_eq!(
            readiness(&document, &scene),
            [false; 5],
            "a bare board configures nothing"
        );

        document.hardware = Some(HardwareConfiguration {
            boards: vec![ElectricalBoardConfiguration {
                board_id: "b".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(
            readiness(&document, &scene)[..2],
            [true, false],
            "project done, no keys yet"
        );

        let mut document = TestDoc::new("d")
            .board("b", &["k"])
            .part("k", 0.0, 0.0)
            .build();
        document.hardware = Some(HardwareConfiguration {
            boards: vec![ElectricalBoardConfiguration {
                board_id: "b".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(
            readiness(&document, &scene)[..2],
            [true, true],
            "a standalone switch is a key"
        );
        assert!(
            !readiness(&document, &scene)[4],
            "review also needs a current wiring plan"
        );

        scene.findings.push(Finding {
            id: "f".into(),
            severity: Severity::Error,
            scope: FindingScope::Layout,
            message: "m".into(),
            target_ids: vec!["k".into()],
        });
        assert!(
            !readiness(&document, &scene)[1],
            "an error on the board's parts blocks layout"
        );
        scene.findings[0].target_ids = vec!["unrelated".into()];
        assert!(
            readiness(&document, &scene)[1],
            "an error elsewhere does not"
        );

        scene.board_readiness.push(BoardReadiness {
            board_id: "b".into(),
            outline: true,
            pcb: true,
            case_ready: true,
        });
        assert!(
            readiness(&document, &scene)[3],
            "case readiness is read from the board scene"
        );
    }

    #[test]
    fn auto_case_review_tracks_board_readiness_without_saved_case_bodies() {
        use boardstudio_model::model::{
            BoardReadiness, ElectricalBoardConfiguration, HardwareConfiguration,
        };
        use boardstudio_web_runtime::test_support::{TestDoc, empty_scene};
        use serde_json::{from_value, json};

        let configuration = ElectricalBoardConfiguration {
            board_id: "b".into(),
            ..Default::default()
        };
        let plan: ElectricalPlan = from_value(json!({
            "jumpers": [], "moduleAliases": {}, "mode": configuration.mode,
            "assignments": [], "rowPins": [], "columnPins": [], "diagnostics": [],
            "fingerprint": "", "boardId": "b", "revision": 0, "freePins": [], "nets": [],
            "diodeDirection": "", "peripherals": [], "peripheralPins": {}, "peripheralTerminals": {}
        }))
        .unwrap();
        let mut document = TestDoc::new("auto-review")
            .board("b", &["key"])
            .part("key", 0., 0.)
            .with(|doc| {
                doc.hardware = Some(HardwareConfiguration {
                    boards: vec![configuration],
                    ..Default::default()
                });
            })
            .build();
        assert!(document.case_bodies.is_empty());
        assert!(document.mechanical.is_none());
        let mut scene = (*empty_scene(0)).clone();
        scene.board_readiness = vec![BoardReadiness {
            board_id: "b".into(),
            outline: false,
            pcb: false,
            case_ready: true,
        }];
        assert_eq!(
            stage_readiness(&document, "b", &scene, Some(&plan)),
            [true; 5]
        );
        scene.board_readiness[0].case_ready = false;
        assert_eq!(
            stage_readiness(&document, "b", &scene, Some(&plan)),
            [true, true, true, false, false]
        );
        document.mechanical_disabled = true;
        assert_eq!(
            stage_readiness(&document, "b", &scene, Some(&plan)),
            [true, true, true, false, true]
        );
    }

    #[test]
    fn stored_stage_names_round_trip_and_legacy_review_maps_to_case() {
        for stage in [
            SetupGuideStage::Project,
            SetupGuideStage::Layout,
            SetupGuideStage::Wiring,
            SetupGuideStage::Case,
        ] {
            assert_eq!(SetupGuideStage::from_storage(stage.as_storage()), stage);
        }
        assert_eq!(
            SetupGuideStage::from_storage("review"),
            SetupGuideStage::Case
        );
        assert_eq!(
            SetupGuideStage::from_storage("unknown"),
            SetupGuideStage::Project
        );
    }
}
