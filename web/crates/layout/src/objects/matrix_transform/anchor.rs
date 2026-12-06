//! Matrix anchor, aggregate pick, follow, and mirror-link relations section.

use crate::matrix_transform_operation::{
    MatrixTransformField as Field, MatrixTransformValue as Value,
};
use crate::objects::TreeContext;
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution};
use boardstudio_model::model::{AggregateMethod, EditOperation, MatrixAnchor};
use boardstudio_web_layout_core::mirror_links::partner_layout;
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
    // A refused detach names the linked partner; the next press confirms it.
    let partner = error().and_then(|msg| {
        let prefix = format!(
            "Detaching {} would move its linked partner ",
            owner.matrix_id
        );
        let (p, tail) = msg.split_once(&prefix)?.1.split_once(';')?;
        let need = format!("make {p} Local to keep its pose and confirm the detach");
        (tail.trim_start() == need).then(|| p.to_owned())
    });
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
            let active = snapshot.document.layouts.iter().find(|layout| {
                layout.board_id == scope.board_id && layout.matrix_ids.contains(&owner.matrix_id)
            })?;
            let partner = partner_layout(&snapshot.document.layouts, active)?;
            let carrier = if active.mirror_link.is_some() {
                active.id.clone()
            } else {
                partner.id.clone()
            };
            Some((scope.board_id, carrier, partner.name.clone()))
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
                if let Some((board_id, link_id, partner_name)) = linked {
                    RelationLine {
                        label: "Mirror link".to_owned(),
                        value: format!("Linked to {partner_name}"),
                        action_label: "Unlink".to_owned(),
                        on_action: EventHandler::new({
                            let runtime = controller.runtime.0.clone();
                            move |()| {
                                let (board_id, link_id) = (board_id.clone(), link_id.clone());
                                error.set(
                                    runtime
                                        .commit(
                                            "layout-matrix-unlink",
                                            EditResolver::new(
                                                "layout-matrix-unlink",
                                                move |accepted: &AcceptedSnapshot| {
                                                    let Some(mut layout) = accepted
                                                        .document
                                                        .layouts
                                                        .iter()
                                                        .find(|l| {
                                                            l.id == link_id
                                                                && l.board_id == board_id
                                                        })
                                                        .cloned()
                                                    else {
                                                        return Resolution::Retire(
                                                            "The selected layout no longer exists."
                                                                .into(),
                                                        );
                                                    };
                                                    layout.mirror_link = None;
                                                    Resolution::submit(
                                                        vec![link_id.clone()],
                                                        EditOperation::SetLayout { layout },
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
                if let Some(partner) = partner { {action(controller, Field::MatrixDetachConfirm, "Confirm detach", Value::Text(partner), error)} }
                else { {action(controller, Field::MatrixDetach, "Detach", Value::Bool(true), error)} }
            }
        }
    }
}
