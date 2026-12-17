//! Contextual Properties and Relationships for one accepted standalone Layout part.
pub use crate::component_inspector::layout_component_edits::ComponentPositionAxis;
pub use crate::component_offset::LayoutConstraintValues;
use crate::component_offset::{
    default_axes_for_source, offset_axes_from_value, offset_axes_value, offset_drafts,
    offset_values,
};
pub use crate::inspector_types::{
    ComponentHeader, ComponentInspectorView, ComponentLayoutBinding, ComponentPosition,
    ComponentRelations, LayoutComponentInspectorOwner,
};
use crate::objects::LayoutWorkspaceState;
use boardstudio_application::Scope;
use boardstudio_model::model::{
    Constraint, ConstraintRelation, Follow, HalfExceptionState, OffsetAxes, PartAnchorValueChange,
    PartOutline, Vec2,
};
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_shared::inspector_fields::{CheckboxField, NumericField, SelectField};
use boardstudio_web_ui_shared::inspector_primitives::{
    PanelAccordion, PanelSection, RelationCard, RelationLine, StatusBadgeTone,
};
use boardstudio_web_ui_shared::keyboard::stop_space_pan;
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use boardstudio_web_ui_shared::ui::callout::{Callout, CalloutVariant};
use boardstudio_web_ui_shared::ui::checkbox::CheckboxState;
use boardstudio_web_ui_shared::ui::field::FieldError;
use boardstudio_web_ui_shared::ui::icons;
use dioxus::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutComponentInspectorOwnerKey {
    pub scope: Option<Scope>,
    pub workspace: Workspace,
    pub part_id: Option<String>,
    pub selected_part_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LayoutComponentInspectorAction {
    SetPosition {
        owner: LayoutComponentInspectorOwner,
        axis: ComponentPositionAxis,
        value: f64,
    },
    AssignLayout {
        owner: LayoutComponentInspectorOwner,
        layout_id: Option<String>,
    },
    SetOutline {
        owner: LayoutComponentInspectorOwner,
        outline: PartOutline,
    },
    SetConstraint {
        owner: LayoutComponentInspectorOwner,
        source_part_id: String,
        values: LayoutConstraintValues,
    },
    RemoveConstraint {
        owner: LayoutComponentInspectorOwner,
        constraint_id: String,
    },
    /// Re-expresses the saved offset constraint on the other axes without moving a part.
    ConvertOffsetAxes {
        owner: LayoutComponentInspectorOwner,
        constraint_id: String,
        to: OffsetAxes,
    },
    NavigateElectrical {
        owner: LayoutComponentInspectorOwner,
    },
    SetMirroredHalfState {
        owner: LayoutComponentInspectorOwner,
        pair_id: String,
        mirror_id: String,
        state: HalfExceptionState,
    },
    /// Ticket 13: edit one carried (Spread/Stagger/Splay) or local
    /// (Offset/Rotation) anchor value of an anchored part.
    SetPartAnchorValue {
        owner: LayoutComponentInspectorOwner,
        change: PartAnchorValueChange,
    },
    /// Ticket 13: change the Follow subset of an anchored part.
    SetPartAnchorFollow {
        owner: LayoutComponentInspectorOwner,
        follow: Follow,
    },
    /// Ticket 13, retarget rule 04: retarget an anchored part's anchor key
    /// (Pick), keeping its stored values so the part moves to the fresh
    /// placement from the new key — or anchor a detached part, which lands
    /// on the picked key with the submitted values.
    SetPartAnchor {
        owner: LayoutComponentInspectorOwner,
        matrix_id: String,
        row: u32,
        column: u32,
        follow: Follow,
    },
    /// Ticket 13: detach an anchored part (Detach), keeping its pose.
    DetachPartAnchor {
        owner: LayoutComponentInspectorOwner,
    },
}

impl LayoutComponentInspectorAction {
    pub fn owner(&self) -> &LayoutComponentInspectorOwner {
        match self {
            LayoutComponentInspectorAction::SetPosition { owner, .. }
            | LayoutComponentInspectorAction::AssignLayout { owner, .. }
            | LayoutComponentInspectorAction::SetOutline { owner, .. }
            | LayoutComponentInspectorAction::SetConstraint { owner, .. }
            | LayoutComponentInspectorAction::RemoveConstraint { owner, .. }
            | LayoutComponentInspectorAction::ConvertOffsetAxes { owner, .. }
            | LayoutComponentInspectorAction::NavigateElectrical { owner }
            | LayoutComponentInspectorAction::SetMirroredHalfState { owner, .. }
            | LayoutComponentInspectorAction::SetPartAnchorValue { owner, .. }
            | LayoutComponentInspectorAction::SetPartAnchorFollow { owner, .. }
            | LayoutComponentInspectorAction::SetPartAnchor { owner, .. }
            | LayoutComponentInspectorAction::DetachPartAnchor { owner } => owner,
        }
    }
}

#[derive(Props, Clone, PartialEq)]
pub struct LayoutComponentInspectorProps {
    pub view: ComponentInspectorView,
    pub on_action: EventHandler<LayoutComponentInspectorAction>,
    #[props(default)]
    pub on_browse_parts: Option<EventHandler<()>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConstraintKind {
    Offset,
    MirrorLine,
}

/// X/Y are unavailable when the part is locked or when a saved relationship on
/// this board drives it (the relationship would overwrite any typed value).
fn position_unavailable(header: &ComponentHeader, relations: &ComponentRelations) -> bool {
    header.locked || relations.active_constraint.is_some()
}

mod anchor;
mod constraint;
mod mirror;
mod outline;
mod properties;

#[component]
pub fn LayoutComponentInspector(props: LayoutComponentInspectorProps) -> Element {
    let layout_state = use_context::<LayoutWorkspaceState>();

    let view = props.view.clone();
    let owner = view.owner.clone();
    let header = &view.header;
    let placement = &view.placement;
    let layout_binding = &view.layout_binding;
    let relations = &view.relations;
    let error = layout_state.component_inspector().error;
    let layout_choice = use_memo(use_reactive((&layout_binding.layout_id,), |(layout,)| {
        Some(layout.unwrap_or_default())
    }));
    let group_selection = header.selection_count > 1;
    let pos_locked = position_unavailable(header, relations);
    let mirrors = mirror::mirror_controls(&owner, relations, props.on_action);
    let anchors = anchor::use_anchor_controls(
        layout_binding,
        header.selection_count,
        pos_locked,
        owner.clone(),
        props.on_action,
        error,
    );
    let outline =
        outline::outline_controls(&owner, placement, header.locked, props.on_action, error);
    let constraint = constraint::use_constraint_controls(
        relations,
        &header.reference,
        &owner,
        props.on_action,
        error,
    );
    let badge_text = if header.locked {
        "Locked".to_owned()
    } else if group_selection {
        format!("{} selected", header.selection_count)
    } else {
        header.definition_kind.clone()
    };
    let badge_tone = if header.locked {
        StatusBadgeTone::Warn
    } else {
        StatusBadgeTone::Neutral
    };
    let has_placement = (!group_selection && !layout_binding.layouts.is_empty())
        || relations.mirrored_half.is_some();
    rsx! {
        div {
            class: "grid min-w-0",
            aria_label: "Component inspector",
            onkeydown: stop_space_pan,
            PanelSection {
                title: "Part position".to_owned(),
                badge: badge_text,
                badge_tone,
                if group_selection {
                    p { class: "od-hint",
                        "{header.selection_count} parts selected. Position edits apply to the selection."
                    }
                } else {
                    p { class: "od-hint", "{header.reference} · {header.definition_name}" }
                    if let Some(notice) = header.envelope_notice.as_ref() {
                        Callout {
                            class: "text-xs leading-[1.45] text-muted-foreground",
                            variant: CalloutVariant::Info,
                            "{notice}"
                        }
                    }
                }
                {properties::position_fields(&owner, placement, pos_locked, error, props.on_action)}
                if let Some(message) = error() {
                    FieldError { "{message}" }
                }
            }
            if has_placement {
                PanelSection { title: "Placement".to_owned(),
                    if !group_selection && !layout_binding.layouts.is_empty() {
                        {
                            properties::layout_assignment(
                                layout_binding,
                                layout_choice,
                                owner.clone(),
                                props.on_action,
                            )
                        }
                    }
                    {mirrors}
                }
            }
            {anchors}
            if !group_selection {
                {outline}
                {constraint}
            }
            if !relations.relationship_summary.is_empty() {
                PanelSection { title: "Relations".to_owned(),
                    RelationCard {
                        RelationLine {
                            label: "Status".to_owned(),
                            value: relations.relationship_summary.clone(),
                            wrap: true,
                        }
                    }
                }
            }
            PanelSection { title: "Part library & wiring".to_owned(),
                div { class: "flex flex-wrap gap-1.5",
                    if let Some(on_browse_parts) = props.on_browse_parts {
                        Button {
                            variant: ButtonVariant::Secondary,
                            onclick: move |_| on_browse_parts.call(()),
                            icons::Layers {}
                            "Open in Parts"
                        }
                    }
                    Button {
                        variant: ButtonVariant::Secondary,
                        onclick: {
                            let action = props.on_action;
                            let owner = owner.clone();
                            move |_| {
                                action.call(LayoutComponentInspectorAction::NavigateElectrical {
                                    owner: owner.clone(),
                                })
                            }
                        },
                        icons::Link {}
                        "Edit electrical connections"
                    }
                }
            }
        }
    }
}
