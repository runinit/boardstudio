//! Shared setup-guide stage, readiness, reveal, and project-creation settlement rules.
use boardstudio_model::{
    electrical::ElectricalPlan,
    model::{Board, HardwareTopology, PartKind, ProjectDoc, SceneDelta, Severity},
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupGuideStageStatus {
    pub ready: bool,
    pub detail: String,
}

/// Project-scoped signal wrapper so PCB, Layout, and Workspaces read guide
/// preferences from Dioxus context without cross-workspace crate edges.
#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
pub struct SetupGuidePreferencesSignal(pub dioxus::prelude::Signal<Option<SetupGuidePreferences>>);

/// Reconcile only accepted name changes; unrelated renders must preserve typing.
pub fn accepted_name_change(
    previous: Option<&(String, String)>,
    current: &(String, String),
) -> Option<(String, String)> {
    previous
        .is_none_or(|previous| previous != current)
        .then(|| current.clone())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuideReveal {
    Guide,
    Settings,
}

#[derive(Debug, PartialEq, Eq)]
pub struct PanelReveal {
    pub objects_open: bool,
    pub inspector_open: bool,
    pub pin_objects: bool,
    pub pin_inspector: bool,
}

pub fn panel_reveal(intent: GuideReveal, compact: bool) -> PanelReveal {
    match intent {
        GuideReveal::Guide => PanelReveal {
            objects_open: true,
            inspector_open: false,
            pin_objects: !compact,
            pin_inspector: false,
        },
        GuideReveal::Settings => PanelReveal {
            objects_open: !compact,
            inspector_open: true,
            pin_objects: false,
            pin_inspector: !compact,
        },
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

fn case_board_configured(document: &ProjectDoc, board_id: &str) -> bool {
    document
        .case_bodies
        .iter()
        .any(|body| body.board_id == board_id)
}

pub fn stage_detail(stage: SetupGuideStage, document: &ProjectDoc, board_id: &str) -> String {
    let board = guide_board(document, board_id);
    match stage {
        SetupGuideStage::Project => {
            if hardware_board_configured(document, board_id) {
                let topology = document
                    .hardware
                    .as_ref()
                    .is_some_and(|hardware| matches!(hardware.topology, HardwareTopology::Split));
                format!(
                    "{} keyboard · {}.",
                    if topology { "Split" } else { "One" },
                    board.map(|board| board.name.as_str()).unwrap_or("Board")
                )
            } else {
                "Choose one keyboard or a split keyboard.".into()
            }
        }
        SetupGuideStage::Layout => "Create a layout and place its assemblies.".into(),
        SetupGuideStage::Wiring => "Resolve the controller and board wiring.".into(),
        SetupGuideStage::Case => {
            if case_board_configured(document, board_id) {
                "Configure construction and clearances, then generate geometry when you are ready."
                    .into()
            } else {
                "Optional: configure a case or continue without one.".into()
            }
        }
        SetupGuideStage::Review => {
            "Complete the required steps for this board before export.".into()
        }
    }
}

pub fn stage_statuses(
    document: &ProjectDoc,
    board_id: &str,
    scene: &SceneDelta,
    wiring_plan: Option<&ElectricalPlan>,
) -> [SetupGuideStageStatus; 5] {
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
    let case_configured = case_board_configured(document, board_id);
    let case_ready = scene
        .board_readiness
        .iter()
        .find(|readiness| readiness.board_id == board_id)
        .is_some_and(|readiness| readiness.case_ready);
    let review_ready =
        board.is_some() && layout_ready && wiring_stage_ready && (!case_configured || case_ready);

    [
        SetupGuideStageStatus {
            ready: project_ready,
            detail: stage_detail(SetupGuideStage::Project, document, board_id),
        },
        SetupGuideStageStatus {
            ready: layout_ready,
            detail: if layout_ready {
                format!(
                    "{key_count} enabled key position{} {} ready.",
                    if key_count == 1 { "" } else { "s" },
                    if key_count == 1 { "is" } else { "are" }
                )
            } else if layout_error_count > 0 {
                format!(
                    "{layout_error_count} layout finding{} need attention.",
                    if layout_error_count == 1 { "" } else { "s" }
                )
            } else {
                "Create a layout and place its assemblies.".into()
            },
        },
        SetupGuideStageStatus {
            ready: wiring_stage_ready,
            detail: if wiring_stage_ready {
                "Controller pins and board nets are applied.".into()
            } else if wiring_current && wiring_ready {
                "Apply the resolved wiring before export.".into()
            } else {
                "Resolve the controller and board wiring.".into()
            },
        },
        SetupGuideStageStatus {
            ready: case_ready,
            detail: if case_configured {
                if case_ready {
                    "Authored case geometry is ready.".into()
                } else {
                    "Review the authored case geometry.".into()
                }
            } else {
                "Optional: configure a case or continue without one.".into()
            },
        },
        SetupGuideStageStatus {
            ready: review_ready,
            detail: if review_ready {
                "The selected board is ready for review and export.".into()
            } else {
                "Complete the required steps for this board before export.".into()
            },
        },
    ]
}
