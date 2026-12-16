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
            let active = layout_for_matrix(
                &snapshot.document.layouts,
                &scope.board_id,
                &owner.matrix_id,
            )?;
            let (pair, partner) = same_board_layout_pair(&snapshot.document, &active.id)?;
            Some((pair.id.clone(), partner.name.clone()))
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
                if let Some((pair_id, partner_name)) = linked {
                    RelationLine {
                        label: "Mirror link".to_owned(),
                        value: format!("Linked to {partner_name}"),
                        action_label: "Unlink".to_owned(),
                        on_action: EventHandler::new({
                            let runtime = controller.runtime.0.clone();
                            move |()| {
                                let pair_id = pair_id.clone();
                                error.set(
                                    runtime
                                        .commit(
                                            "layout-matrix-unlink",
                                            EditResolver::new(
                                                "layout-matrix-unlink",
                                                move |accepted: &AcceptedSnapshot| {
                                                    if !accepted
                                                        .document
                                                        .mirrored_pairs
                                                        .iter()
                                                        .any(|pair| pair.id == pair_id)
                                                    {
                                                        return Resolution::Retire(
                                                            "The mirrored pair no longer exists."
                                                                .into(),
                                                        );
                                                    }
                                                    Resolution::submit(
                                                        vec![pair_id.clone()],
                                                        EditOperation::UnlinkHalves {
                                                            pair_id: pair_id.clone(),
                                                        },
                                                    )
                                                },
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
