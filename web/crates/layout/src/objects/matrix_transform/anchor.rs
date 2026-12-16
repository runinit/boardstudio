//! Matrix anchor, aggregate pick, follow, and mirror-link relations section.

use crate::matrix_transform_operation::{
    MatrixTransformField as Field, MatrixTransformValue as Value,
};
use crate::objects::TreeContext;
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution};
use boardstudio_model::mirrored_half::{layout_for_matrix, same_board_layout_pair};
use boardstudio_model::model::{AggregateMethod, EditOperation, MatrixAnchor};
use boardstudio_web_ui_shared::inspector_fields::SelectField;
use boardstudio_web_ui_shared::inspector_primitives::{
    PanelSection, RelationCard, RelationLine, SubSection,
};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use dioxus::prelude::*;

use super::controls::{action, toggle};
use super::{MatrixTransformController, MatrixTransformInspectorOwner};

pub(super) struct AnchorPick {
    pub pending: bool,
    pub on_pick: EventHandler<()>,
    pub on_cancel: EventHandler<()>,
    pub on_navigate: EventHandler<TreeContext>,
}

pub(super) fn anchor_controls(
    controller: &MatrixTransformController,
    owner: &MatrixTransformInspectorOwner,
    anchor: Option<&MatrixAnchor>,
    mut error: Signal<Option<String>>,
    pick: AnchorPick,
) -> Element {
    let AnchorPick {
        pending,
        on_pick,
        on_cancel,
        on_navigate,
    } = pick;
    let aggregate = anchor.and_then(|a| a.aggregate.as_ref());
    let mut picked = (controller.aggregate_pick_draft)()
        .filter(|(o, _)| o == owner)
        .map_or_else(Vec::new, |(_, p)| p);
    picked.retain(|p| aggregate.is_none_or(|a| !a.parts.contains(p)));
    let anchor_summary = if let Some(anchor) = anchor {
        if let Some(aggregate) = aggregate {
            format!("Aggregate ({} parts)", aggregate.parts.len())
        } else {
            format!(
                "{} · R{} C{}",
                anchor.matrix_id,
                anchor.row + 1,
                anchor.column + 1
            )
        }
    } else {
        "Board origin".to_owned()
    };
    let action_label = if pending {
        "Cancel pick"
    } else if aggregate.is_some() {
        "Pick parts"
    } else {
        "Pick anchor"
    };
    let linked = controller
        .runtime
        .0
        .scope()
        .zip(controller.runtime.0.model().accepted)
        .and_then(|(scope, snapshot)| {
            let resolved = boardstudio_application::resolved_document(&snapshot.document);
            let active = layout_for_matrix(&resolved.layouts, &scope.board_id, &owner.matrix_id)?;
            let (pair, partner) = same_board_layout_pair(&resolved, &active.id)?;
            Some((
                scope,
                owner.matrix_id.clone(),
                pair.id.clone(),
                partner.name.clone(),
            ))
        });
    rsx! {
        PanelSection { title: "Relations".to_owned(),
            RelationCard {
                RelationLine {
                    label: "Anchor".to_owned(),
                    value: anchor_summary,
                    action_label: action_label,
                    on_action: EventHandler::new({
                        let c = controller.clone();
                        move |()| {
                            if pending {
                                c.clear_aggregate_pick();
                                on_cancel.call(());
                            } else {
                                on_pick.call(());
                            }
                        }
                    }),
                }
                if let Some((captured_scope, matrix_id, pair_id, partner_name)) = linked {
                    RelationLine {
                        label: "Mirror link".to_owned(),
                        value: format!("Linked to {partner_name}"),
                        action_label: "Unlink".to_owned(),
                        on_action: EventHandler::new({
                            let runtime = controller.runtime.0.clone();
                            move |()| {
                                if runtime.scope().as_ref() != Some(&captured_scope) {
                                    error.set(Some(
                                        "The active board changed before unlinking the pair.".into(),
                                    ));
                                    return;
                                }
                                error.set(
                                    runtime
                                        .commit(
                                            "layout-matrix-unlink",
                                            unlink_pair_resolver(
                                                captured_scope.clone(),
                                                matrix_id.clone(),
                                                pair_id.clone(),
                                            ),
                                        )
                                        .err(),
                                );
                            }
                        }),
                    }
                }
            }
            if let Some(anchor) = anchor {
                if let Some(aggregate) = aggregate {
                    SelectField::<AggregateMethod> {
                        label: "Method", value: aggregate.method,
                        options: vec![(AggregateMethod::Average, "Average".to_owned()), (AggregateMethod::Intersect, "Intersection".to_owned())],
                        on_commit: { let c = controller.clone(); move |n| error.set(c.edit(Field::MatrixAnchorMethod, Value::AnchorMethod(n)).err()) },
                    }
                    for (index, part) in aggregate.parts.iter().enumerate() {
                        div { key: "{part.matrix_id}-{part.row}-{part.column}", class: "flex flex-wrap items-center gap-1.5",
                            Button { variant: ButtonVariant::Secondary,
                                onclick: { let tree = TreeContext::Key { matrix_id: part.matrix_id.clone(), row: part.row, column: part.column }; move |_| on_navigate.call(tree.clone()) },
                                "{part.matrix_id} · R{part.row + 1} C{part.column + 1}"
                            }
                            Button { variant: ButtonVariant::Secondary, disabled: aggregate.parts.len() <= 1,
                                onclick: { let (c, mut rem) = (controller.clone(), aggregate.parts.clone()); rem.remove(index); move |_| error.set(c.edit(Field::MatrixAnchorParts, Value::AnchorParts(rem.clone())).err()) },
                                "Remove"
                            }
                        }
                    }
                    if pending && !picked.is_empty() {
                        Button { variant: ButtonVariant::Secondary,
                            onclick: { let (c, mut next) = (controller.clone(), aggregate.parts.clone()); next.extend(picked.clone()); move |_| { error.set(c.edit(Field::MatrixAnchorParts, Value::AnchorParts(next.clone())).err()); c.clear_aggregate_pick(); on_cancel.call(()); } },
                            "Add {picked.len()} picked parts"
                        }
                    }
                }
                SubSection { title: "Follow".to_owned(),
                    div { class: "flex flex-wrap gap-3",
                        {toggle(controller, Field::MatrixFollowX, "X", anchor.follow.x, error)}
                        {toggle(controller, Field::MatrixFollowY, "Y", anchor.follow.y, error)}
                        {toggle(controller, Field::MatrixFollowRotation, "Rotation", anchor.follow.rotation, error)}
                    }
                }
                {action(controller, Field::MatrixDetach, "Detach", Value::Bool(true), error)}
            }
        }
    }
}

fn unlink_pair_resolver(
    captured_scope: boardstudio_application::Scope,
    matrix_id: String,
    pair_id: String,
) -> EditResolver {
    EditResolver::new(
        "layout-matrix-unlink",
        move |accepted: &AcceptedSnapshot| {
            if accepted.session_epoch != captured_scope.session_epoch
                || accepted.document.id != captured_scope.document_id
            {
                return Resolution::Retire(
                    "The active document changed before unlinking the pair.".into(),
                );
            }
            let resolved = boardstudio_application::resolved_document(&accepted.document);
            let current =
                layout_for_matrix(&resolved.layouts, &captured_scope.board_id, &matrix_id)
                    .and_then(|active| same_board_layout_pair(&resolved, &active.id))
                    .is_some_and(|(pair, _)| pair.id == pair_id);
            if !current {
                return Resolution::Retire(
                    "The mirrored pair no longer owns this matrix on the active board.".into(),
                );
            }
            Resolution::submit(
                vec![pair_id.clone()],
                EditOperation::UnlinkHalves {
                    pair_id: pair_id.clone(),
                },
            )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::{Scope, SessionEpoch, SnapshotToken};
    use boardstudio_core::CoreEngine;
    use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair, mirrored_matrix_id};
    use boardstudio_model::model::{
        Board, EditCommand, EditPhase, Layout, Matrix, MatrixCell, Pose2, ProjectDoc, Vec2,
    };
    use std::sync::Arc;

    #[test]
    fn unlink_resolver_validates_scope_and_pair_ownership() {
        let mut initial = ProjectDoc::empty("doc-a", "Doc A");
        initial.boards.push(Board {
            id: "board-1".into(),
            name: "Board 1".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        initial.definitions.push(
            serde_json::from_value(serde_json::json!({
                "id": "switch", "name": "Switch", "kind": "switch",
                "courtyard": [{"x": -3.0, "y": -3.0}, {"x": 3.0, "y": -3.0}, {"x": 3.0, "y": 3.0}],
                "pads": []
            }))
            .unwrap(),
        );
        let mut engine = CoreEngine::new();
        engine.open(initial).expect("open doc");
        let mut doc = engine
            .commit_edit(EditCommand {
                base_revision: 0,
                transaction_id: "add-matrix".into(),
                phase: EditPhase::Commit,
                target_ids: vec!["m-left".into()],
                operation: EditOperation::SetMatrix {
                    matrix: Matrix {
                        id: "m-left".into(),
                        name: None,
                        rows: 1,
                        columns: 1,
                        pitch: Vec2 { x: 19.0, y: 19.0 },
                        origin: Vec2::default(),
                        definition_id: "switch".into(),
                        part_ids: vec![],
                        board_id: Some("board-1".into()),
                        mirror: None,
                        rotation: None,
                        edge_gap: None,
                        diode_direction: None,
                        column_layout: vec![],
                        row_layout: vec![],
                        anchor: None,
                        cells: vec![MatrixCell {
                            shift: None,
                            bend: None,
                            deleted: false,
                            row: 0,
                            column: 0,
                            enabled: true,
                            definition_id: None,
                            variant: None,
                            offset: None,
                            rotation: None,
                            assemblies: vec![],
                            assemblies_local: None,
                        }],
                    },
                    definitions: None,
                },
            })
            .unwrap()
            .document;
        doc.layouts = vec![
            Layout {
                id: "left".into(),
                name: "Left".into(),
                board_id: "board-1".into(),
                matrix_ids: vec!["m-left".into()],
                part_ids: vec![],
                mirror_link: None,
            },
            Layout {
                id: "right".into(),
                name: "Right".into(),
                board_id: "board-1".into(),
                matrix_ids: vec![],
                part_ids: vec![],
                mirror_link: None,
            },
        ];
        doc.mirrored_pairs.push(MirroredPair {
            id: "pair-1".into(),
            source: MirrorDestination::SameBoardLayout("left".into()),
            destination: MirrorDestination::SameBoardLayout("right".into()),
            mapping: Pose2 {
                at: Vec2 { x: 100.0, y: 0.0 },
                rotation: 0.0,
            },
            overrides: vec![],
        });
        let opened = engine.open(doc).expect("open paired");
        let snapshot = AcceptedSnapshot {
            token: SnapshotToken(1),
            session_epoch: SessionEpoch(3),
            document: Arc::new(opened.document),
            scene: Arc::new(opened.scene),
        };
        let scope = Scope {
            session_epoch: SessionEpoch(3),
            scope_epoch: 0,
            document_id: "doc-a".into(),
            board_id: "board-1".into(),
            instance_id: None,
        };
        let derived_id = mirrored_matrix_id("pair-1", "m-left");

        for matrix_id in ["m-left", derived_id.as_str()] {
            assert!(matches!(
                unlink_pair_resolver(scope.clone(), matrix_id.into(), "pair-1".into())
                    .resolve(&snapshot),
                Resolution::Submit(edit) if matches!(edit.operation, EditOperation::UnlinkHalves { ref pair_id } if pair_id == "pair-1")
            ));
        }
        assert!(matches!(
            unlink_pair_resolver(
                Scope {
                    board_id: "board-2".into(),
                    ..scope.clone()
                },
                "m-left".into(),
                "pair-1".into(),
            )
            .resolve(&snapshot),
            Resolution::Retire(_)
        ));
        assert!(matches!(
            unlink_pair_resolver(
                Scope {
                    document_id: "doc-b".into(),
                    ..scope.clone()
                },
                "m-left".into(),
                "pair-1".into(),
            )
            .resolve(&snapshot),
            Resolution::Retire(_)
        ));
        assert!(matches!(
            unlink_pair_resolver(
                Scope {
                    session_epoch: SessionEpoch(9),
                    ..scope.clone()
                },
                "m-left".into(),
                "pair-1".into(),
            )
            .resolve(&snapshot),
            Resolution::Retire(_)
        ));
        assert!(matches!(
            unlink_pair_resolver(scope, "m-left".into(), "other-pair".into()).resolve(&snapshot),
            Resolution::Retire(_)
        ));
    }
}
