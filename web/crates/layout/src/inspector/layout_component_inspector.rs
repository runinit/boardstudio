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
use crate::objects::{
    ComponentInspectorDraftEntry, ComponentInspectorDraftOwner, LayoutInspectorTab,
    LayoutWorkspaceState,
};
use boardstudio_application::Scope;
use boardstudio_model::model::{
    Constraint, ConstraintRelation, Follow, HalfExceptionState, MirrorAxis, OffsetAxes,
    PartAnchorValueChange, PartOutline, Vec2,
};
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_shared::inspector_fields::{
    CheckboxField, DraftField, InspectorSection, NumericField, SelectField,
};
use boardstudio_web_ui_shared::keyboard::stop_space_pan;
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use boardstudio_web_ui_shared::ui::callout::{Callout, CalloutVariant};
use boardstudio_web_ui_shared::ui::checkbox::CheckboxState;
use boardstudio_web_ui_shared::ui::field::FieldError;
use boardstudio_web_ui_shared::ui::tabs::{Tabs, TabsContent, TabsList, TabsTrigger};
use dioxus::prelude::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutComponentInspectorOwnerKey {
    pub scope: Option<Scope>,
    pub workspace: Workspace,
    pub part_id: Option<String>,
    pub selected_part_ids: Vec<String>,
}

#[derive(Default)]
pub struct LayoutComponentInspectorLifetime {
    current: Cell<u64>,
    key: RefCell<Option<LayoutComponentInspectorOwnerKey>>,
}

impl LayoutComponentInspectorLifetime {
    pub fn update(&self, key: Option<LayoutComponentInspectorOwnerKey>) -> u64 {
        let mut current_key = self.key.borrow_mut();
        if *current_key != key {
            self.current.set(self.current.get().wrapping_add(1).max(1));
            *current_key = key;
        }
        self.current.get()
    }

    pub fn current_generation(&self) -> u64 {
        self.current.get()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum LayoutComponentInspectorAction {
    SetPosition {
        owner: LayoutComponentInspectorOwner,
        axis: ComponentPositionAxis,
        value: f64,
        submitted_draft: String,
    },
    AssignLayout {
        owner: LayoutComponentInspectorOwner,
        layout_id: Option<String>,
    },
    SetOutline {
        owner: LayoutComponentInspectorOwner,
        outline: PartOutline,
        submitted_draft: String,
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
    SetPartMirrored {
        owner: LayoutComponentInspectorOwner,
        part_id: String,
        mirrored: bool,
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
            | LayoutComponentInspectorAction::SetPartMirrored { owner, .. }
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
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConstraintKind {
    Offset,
    Mirror,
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

/// Owner-tagged margin draft wiring for the outline section: the entry signal,
/// the current owner identity for tagging commits, and the derived display
/// string.
#[derive(Clone, Copy)]
struct MarginDraft<'a> {
    signal: Signal<Option<ComponentInspectorDraftEntry>>,
    identity: &'a ComponentInspectorDraftOwner,
    display: &'a str,
}

/// Purely derive the displayed string for one draft field: a dirty entry tagged
/// with the current owner shows its text, anything else (no entry, a clean
/// entry, or an entry from a previous owner) shows the accepted value. Zero
/// signal writes during render; the dispatcher clears the entry on commit.
fn draft_display(
    entry: &Option<ComponentInspectorDraftEntry>,
    owner: &ComponentInspectorDraftOwner,
    accepted: &str,
) -> String {
    entry.as_ref().map_or_else(
        || accepted.to_owned(),
        |entry| {
            DraftField {
                owner: &entry.owner,
                accepted_baseline: &entry.baseline,
                draft: &entry.text,
            }
            .display_value(owner, accepted)
            .to_owned()
        },
    )
}

#[component]
pub fn LayoutComponentInspector(props: LayoutComponentInspectorProps) -> Element {
    let layout_state = use_context::<LayoutWorkspaceState>();
    let mirror_section_open = use_signal(|| false);
    let outline_section_open = use_signal(|| false);

    let view = props.view.clone();
    let owner = view.owner.clone();
    let header = &view.header;
    let placement = &view.placement;
    let layout_binding = &view.layout_binding;
    let relations = &view.relations;
    // Selection lifetime is independent from the accepted snapshot. A newer
    // accepted revision must refresh action admission without discarding
    // unrelated dirty fields or the user's selected Inspector tab.
    let identity: ComponentInspectorDraftOwner = (
        owner.scope.clone(),
        owner.context_generation,
        owner.part_id.clone(),
        owner.selected_part_ids.clone(),
    );
    let mut tab = layout_state.inspector_tab();
    let drafts = layout_state.component_inspector();
    let mut x = drafts.x;
    let mut y = drafts.y;
    let mut margin = drafts.margin;
    let x_failure = drafts.x_failure;
    let y_failure = drafts.y_failure;
    let margin_failure = drafts.margin_failure;
    let layout_choice = use_memo(use_reactive((&layout_binding.layout_id,), |(layout,)| {
        Some(layout.unwrap_or_default())
    }));
    let error = drafts.error;
    let initial_position = placement.position;
    let initial_outline = placement.outline.clone();
    let accepted_x = format!("{:.2}", initial_position.x);
    let accepted_y = format!("{:.2}", initial_position.y);
    let accepted_margin = initial_outline
        .margin
        .map(|v| v.to_string())
        .unwrap_or_default();
    let x_display = draft_display(&x(), &identity, &accepted_x);
    let y_display = draft_display(&y(), &identity, &accepted_y);
    let margin_display = draft_display(&margin(), &identity, &accepted_margin);
    let mut position_error = error;
    // Non-reactive commit context: refreshing a CopyValue during render never
    // schedules an update, and keeps the commit closure Copy so both position
    // fields can own it.
    let mut commit_context = use_hook(|| {
        CopyValue::new((
            identity.clone(),
            accepted_x.clone(),
            accepted_y.clone(),
            owner.clone(),
        ))
    });
    commit_context.set((
        identity.clone(),
        accepted_x.clone(),
        accepted_y.clone(),
        owner.clone(),
    ));
    let commit_action = props.on_action;
    let commit_position = move |axis, value: f64| {
        let (owner_identity, baseline_x, baseline_y, action_owner) = commit_context.read().clone();
        let draft = value.to_string();
        let baseline = match axis {
            ComponentPositionAxis::X => baseline_x,
            ComponentPositionAxis::Y => baseline_y,
        };
        let entry = Some(ComponentInspectorDraftEntry {
            owner: owner_identity,
            baseline,
            text: draft.clone(),
        });
        match axis {
            ComponentPositionAxis::X => x.set(entry),
            ComponentPositionAxis::Y => y.set(entry),
        }
        position_error.set(None);
        commit_action.call(LayoutComponentInspectorAction::SetPosition {
            owner: action_owner,
            axis,
            value,
            submitted_draft: draft,
        });
    };
    let group_selection = header.selection_count > 1;
    let pos_locked = position_unavailable(header, relations);
    let mirrors = mirror::mirror_controls(&owner, relations, props.on_action, mirror_section_open);
    let anchors = anchor::use_anchor_controls(
        layout_binding,
        header.selection_count,
        pos_locked,
        owner.clone(),
        props.on_action,
        error,
    );
    let outline = outline::outline_controls(
        &owner,
        placement,
        header.locked,
        props.on_action,
        outline_section_open,
        error,
        MarginDraft {
            signal: margin,
            identity: &identity,
            display: &margin_display,
        },
    );
    let (constraint, mut reset_constraint) = constraint::use_constraint_controls(
        relations,
        &header.reference,
        &identity,
        owner.clone(),
        props.on_action,
        error,
    );
    // Clearing the tagged entries falls back to the accepted values with zero
    // render-time writes.
    let reset_properties_drafts = move || {
        x.set(None);
        y.set(None);
        margin.set(None);
        reset_constraint();
    };
    rsx! {
        section {
            class: "grid min-w-0 content-start gap-3 px-4 pt-3 pb-5 text-foreground [&_h2]:m-0 [&_h3]:m-0 [&_p]:m-0 [&_fieldset_small]:text-[11px] [&_fieldset_small]:leading-[1.45] [&_fieldset_small]:text-muted-foreground",
            aria_label: "Component inspector",
            onkeydown: stop_space_pan,
            header { class: "flex items-start justify-between gap-2 [&_h2]:text-base [&_h2]:font-semibold [&_h2]:[overflow-wrap:anywhere]",
                h2 { "{header.reference}" }
                if header.locked {
                    span { class: "flex-none rounded-[9px] border border-border px-1.5 py-0.5 text-[11px] text-muted-foreground",
                        "Locked"
                    }
                }
            }
            Tabs {
                horizontal: true,
                value: Some(
                    if tab() == LayoutInspectorTab::Properties {
                        "properties".to_owned()
                    } else {
                        "relations".to_owned()
                    },
                ),
                on_value_change: {
                    let mut reset = reset_properties_drafts;
                    move |value: String| {
                        let next = if value == "relations" {
                            LayoutInspectorTab::Relations
                        } else {
                            LayoutInspectorTab::Properties
                        };
                        if next == LayoutInspectorTab::Properties && *tab.peek() != next {
                            reset();
                        }
                        tab.set(next);
                    }
                },
                TabsList {
                    aria_label: "Inspector details",
                    class: "layout-inspector-tabs",
                    TabsTrigger { index: 0usize, value: "properties", "Properties" }
                    TabsTrigger { index: 1usize, value: "relations", "Relations" }
                }
                TabsContent { index: 0usize, value: "properties",
                    if group_selection {
                        p {
                            "{header.selection_count} parts selected. Position edits apply to the selection."
                        }
                    } else {
                        p { class: "grid min-w-0 grid-cols-[1fr_auto] items-baseline gap-[5px] text-[13px] text-foreground [&_span]:text-xs [&_span]:leading-[1.45] [&_span]:text-muted-foreground",
                            "{header.definition_name}"
                            span { "{header.definition_kind}" }
                        }
                        if let Some(notice) = header.envelope_notice.as_ref() {
                            Callout {
                                class: "text-xs leading-[1.45] text-muted-foreground",
                                variant: CalloutVariant::Info,
                                "{notice}"
                            }
                        }
                    }
                    {mirrors}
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
                    {anchors}
                    {properties::position_fields(
                        &owner,
                        placement,
                        pos_locked,
                        &x_display,
                        &y_display,
                        commit_position,
                    )}
                    if !group_selection {
                        {outline}
                        {constraint}
                    }
                    if let Some(message) = x_failure()
                        .or_else(&*y_failure)
                        .or_else(&*margin_failure)
                        .or_else(&*error)
                    {
                        FieldError { "{message}" }
                    }
                    Button {
                        variant: ButtonVariant::Secondary,
                        class: "min-h-[34px] justify-self-start text-left",
                        button_type: "button",
                        onclick: {
                            let action = props.on_action;
                            let owner = owner.clone();
                            move |_| {
                                action
                                    .call(LayoutComponentInspectorAction::NavigateElectrical {
                                        owner: owner.clone(),
                                    })
                            }
                        },
                        "Edit electrical connections"
                    }
                }
                TabsContent { index: 1usize, value: "relations",
                    h2 { "Relationships" }
                    p { class: "text-xs leading-normal", "{relations.relationship_summary}" }
                    Button {
                        variant: ButtonVariant::Secondary,
                        button_type: "button",
                        onclick: move |_| tab.set(LayoutInspectorTab::Properties),
                        "Go to Properties"
                    }
                    p { class: "text-xs leading-[1.45] text-muted-foreground",
                        "Matrix rows and columns share pitch, stagger and splay. Edit those in Properties."
                    }
                }
            }
        }
    }
}
