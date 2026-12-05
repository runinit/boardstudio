use super::*;
use boardstudio_web_ui_shared::inspector_primitives::SubSection;

#[derive(Clone, Debug, PartialEq)]
struct AnchorDraft {
    matrix_id: String,
    row: String,
    column: String,
    follow: Follow,
}

impl AnchorDraft {
    fn from_binding(layout_binding: &ComponentLayoutBinding) -> Self {
        let matrix_id = layout_binding
            .anchor
            .as_ref()
            .map(|anchor| anchor.matrix_id.clone())
            .or_else(|| {
                layout_binding
                    .anchor_choices
                    .first()
                    .map(|choice| choice.matrix_id.clone())
            })
            .unwrap_or_default();
        let row = layout_binding
            .anchor
            .as_ref()
            .map(|anchor| (anchor.row + 1).to_string())
            .unwrap_or_else(|| "1".to_owned());
        let column = layout_binding
            .anchor
            .as_ref()
            .map(|anchor| (anchor.column + 1).to_string())
            .unwrap_or_else(|| "1".to_owned());
        let follow = layout_binding
            .anchor
            .as_ref()
            .map(|anchor| anchor.follow)
            .unwrap_or(Follow {
                x: true,
                y: true,
                rotation: true,
            });
        Self {
            matrix_id,
            row,
            column,
            follow,
        }
    }
}

pub(super) fn use_anchor_controls(
    layout_binding: &ComponentLayoutBinding,
    selection_count: usize,
    anchor_locked: bool,
    owner: LayoutComponentInspectorOwner,
    on_action: EventHandler<LayoutComponentInspectorAction>,
    error: Signal<Option<String>>,
) -> Element {
    let accepted_draft = AnchorDraft::from_binding(layout_binding);
    let mut draft = use_signal(|| accepted_draft.clone());
    let reset_key = (owner.clone(), accepted_draft);
    use_effect(use_reactive((&reset_key,), move |((_, next),)| {
        draft.set(next);
    }));
    let current = draft.read().clone();
    // Ticket 13: column-vocabulary commits. Number fields parse on Enter or
    // blur; Follow, Pick and Detach submit immediately.
    let commit_anchor_value: Rc<dyn Fn(PartAnchorValueChange)> = {
        let action = on_action;
        let owner = owner.clone();
        Rc::new(move |change| {
            action.call(LayoutComponentInspectorAction::SetPartAnchorValue {
                owner: owner.clone(),
                change,
            })
        })
    };
    let commit_anchor_follow: Rc<dyn Fn(Follow)> = {
        let action = on_action;
        let owner = owner.clone();
        Rc::new(move |follow| {
            action.call(LayoutComponentInspectorAction::SetPartAnchorFollow {
                owner: owner.clone(),
                follow,
            })
        })
    };
    let commit_anchor_pick: Rc<dyn Fn(String, u32, u32, Follow)> = {
        let action = on_action;
        let owner = owner.clone();
        Rc::new(move |matrix_id, row, column, follow| {
            action.call(LayoutComponentInspectorAction::SetPartAnchor {
                owner: owner.clone(),
                matrix_id,
                row,
                column,
                follow,
            })
        })
    };
    let commit_anchor_detach: Rc<dyn Fn()> = {
        let action = on_action;
        let owner = owner.clone();
        Rc::new(move || {
            action.call(LayoutComponentInspectorAction::DetachPartAnchor {
                owner: owner.clone(),
            })
        })
    };
    let anchor_follow = layout_binding.anchor.as_ref().map(|anchor| anchor.follow);
    // Ticket 13: one shared applier for the Follow X/Y/Rotation toggles.
    let apply_follow = {
        let commit = commit_anchor_follow.clone();
        move |axis: u8, next: CheckboxState| {
            let mut follow = anchor_follow.unwrap_or(Follow {
                x: true,
                y: true,
                rotation: true,
            });
            let checked = next == CheckboxState::Checked;
            match axis {
                0 => follow.x = checked,
                1 => follow.y = checked,
                _ => follow.rotation = checked,
            }
            commit(follow);
        }
    };
    let anchor_follow_text = layout_binding.anchor.as_ref().map(|anchor| {
        let mut parts = Vec::new();
        if anchor.follow.x {
            parts.push("X");
        }
        if anchor.follow.y {
            parts.push("Y");
        }
        if anchor.follow.rotation {
            parts.push("rotation");
        }
        if parts.is_empty() {
            "none".to_owned()
        } else {
            parts.join(", ")
        }
    });
    // Ticket 13: cloned before the render so Pick closures borrow the list,
    // not the projection the anchor sections also read.
    let anchor_choices = layout_binding.anchor_choices.clone();
    let anchor_number_field =
        move |label: &'static str,
              aria: &'static str,
              field: &'static str,
              current: f64,
              change: Rc<dyn Fn(f64) -> PartAnchorValueChange>| {
            let commit = commit_anchor_value.clone();
            let value = format!("{current:.2}").parse::<f64>().unwrap_or(current);
            rsx! {
                NumericField {
                    id: format!("part-anchor-{field}"),
                    label,
                    aria_label: aria,
                    value,
                    precision: 2,
                    disabled_reason: anchor_locked.then(|| "Position is unavailable".to_owned()),
                    on_commit: move |value| commit(change(value)),
                }
            }
        };
    let anchor_badge = if layout_binding.anchor.is_some() {
        "Anchored"
    } else {
        "Detached"
    };
    let anchor_badge_tone = if layout_binding.anchor.is_some() {
        StatusBadgeTone::Ready
    } else {
        StatusBadgeTone::Neutral
    };
    rsx! {
        if selection_count <= 1 && !layout_binding.anchor_choices.is_empty() {
            PanelAccordion {
                title: "Part anchor".to_owned(),
                aria_label: "Part anchor".to_owned(),
                badge: anchor_badge,
                badge_tone: anchor_badge_tone,
                default_open: layout_binding.anchor.is_some(),
                div { class: "grid min-w-0 gap-2.5",
            if let Some(anchor) = layout_binding.anchor.as_ref() {
                p { class: "od-hint m-0",
                    "Anchored to {anchor.key_label()} · follows {anchor_follow_text.as_deref().unwrap_or(\"none\")}"
                }
                SubSection {
                    title: "Carried from the anchor".to_owned(),
                    badge: "anchor frame",
                    div { class: "od-field-row",
                        {
                            anchor_number_field(
                                "Spread (mm)",
                                "Anchor spread millimetres",
                                "spread",
                                anchor.spread,
                                Rc::new(PartAnchorValueChange::Spread),
                            )
                        }
                        {
                            anchor_number_field(
                                "Stagger (mm)",
                                "Anchor stagger millimetres",
                                "stagger",
                                anchor.stagger,
                                Rc::new(PartAnchorValueChange::Stagger),
                            )
                        }
                        {
                            anchor_number_field(
                                "Splay (degrees)",
                                "Anchor splay degrees",
                                "splay",
                                anchor.splay,
                                Rc::new(PartAnchorValueChange::Splay),
                            )
                        }
                    }
                }
                SubSection {
                    title: "This part only".to_owned(),
                    badge: "mm, deg",
                    div { class: "od-field-row",
                        {
                            anchor_number_field(
                                "Offset X (mm)",
                                "Anchor offset X millimetres",
                                "offset-x",
                                anchor.offset.x,
                                Rc::new({
                                    let y = anchor.offset.y;
                                    move |x| PartAnchorValueChange::Offset(Vec2 { x, y })
                                }),
                            )
                        }
                        {
                            anchor_number_field(
                                "Offset Y (mm)",
                                "Anchor offset Y millimetres",
                                "offset-y",
                                anchor.offset.y,
                                Rc::new({
                                    let x = anchor.offset.x;
                                    move |y| PartAnchorValueChange::Offset(Vec2 { x, y })
                                }),
                            )
                        }
                        {
                            anchor_number_field(
                                "Rotation (degrees)",
                                "Anchor rotation degrees",
                                "rotation",
                                anchor.rotation,
                                Rc::new(PartAnchorValueChange::Rotation),
                            )
                        }
                    }
                }
                SubSection { title: "Follow".to_owned(),
                    div { class: "flex flex-wrap gap-3",
                        CheckboxField {
                            inline: true,
                            label: "X",
                            id: "anchor-follow-x",
                            aria_label: "Follow X",
                            disabled: anchor_locked,
                            checked: if anchor_follow.is_some_and(|follow| follow.x) { CheckboxState::Checked } else { CheckboxState::Unchecked },
                            on_checked_change: {
                                let apply = apply_follow.clone();
                                move |next| apply(0, next)
                            },
                        }
                        CheckboxField {
                            inline: true,
                            label: "Y",
                            id: "anchor-follow-y",
                            aria_label: "Follow Y",
                            disabled: anchor_locked,
                            checked: if anchor_follow.is_some_and(|follow| follow.y) { CheckboxState::Checked } else { CheckboxState::Unchecked },
                            on_checked_change: {
                                let apply = apply_follow.clone();
                                move |next| apply(1, next)
                            },
                        }
                        CheckboxField {
                            inline: true,
                            label: "Rotation",
                            id: "anchor-follow-rotation",
                            aria_label: "Follow rotation",
                            disabled: anchor_locked,
                            checked: if anchor_follow.is_some_and(|follow| follow.rotation) { CheckboxState::Checked } else { CheckboxState::Unchecked },
                            on_checked_change: {
                                let apply = apply_follow.clone();
                                move |next| apply(2, next)
                            },
                        }
                    }
                }
                Button {
                    button_type: "button",
                    variant: ButtonVariant::Secondary,
                    disabled: anchor_locked,
                    onclick: {
                        let commit = commit_anchor_detach.clone();
                        move |_| commit()
                    },
                    "Detach"
                }
            } else {
                p { class: "od-hint m-0", "Detached · placed from the half origin." }
            }
            SubSection { title: "Pick anchor".to_owned(),
                SelectField::<String> {
                    id: "anchor-matrix",
                    label: "Anchor matrix",
                    aria_label: "Anchor matrix",
                    value: current.matrix_id.clone(),
                    disabled: anchor_locked,
                    options: layout_binding
                        .anchor_choices
                        .iter()
                        .map(|choice| (choice.matrix_id.clone(), choice.matrix_name.clone()))
                        .collect(),
                    on_commit: move |choice: String| draft.write().matrix_id = choice,
                }
                div { class: "od-field-row",
                    NumericField {
                        id: "anchor-row",
                        label: "Row",
                        step: Some(1.0),
                        min: Some(1.0),
                        value: current.row.parse::<f64>().unwrap_or(1.0),
                        aria_label: "Anchor row",
                        disabled_reason: anchor_locked.then(|| "Anchor is unavailable".to_owned()),
                        on_commit: move |value: f64| draft.write().row = value.to_string(),
                    }
                    NumericField {
                        id: "anchor-column",
                        label: "Column",
                        step: Some(1.0),
                        min: Some(1.0),
                        value: current.column.parse::<f64>().unwrap_or(1.0),
                        aria_label: "Anchor column",
                        disabled_reason: anchor_locked.then(|| "Anchor is unavailable".to_owned()),
                        on_commit: move |value: f64| draft.write().column = value.to_string(),
                    }
                }
                div { class: "flex flex-wrap gap-3",
                    CheckboxField {
                        inline: true,
                        label: "X",
                        id: "pick-follow-x",
                        aria_label: "Pick follows X",
                        disabled: anchor_locked,
                        checked: if current.follow.x { CheckboxState::Checked } else { CheckboxState::Unchecked },
                        on_checked_change: move |next| draft.write().follow.x = next == CheckboxState::Checked,
                    }
                    CheckboxField {
                        inline: true,
                        label: "Y",
                        id: "pick-follow-y",
                        aria_label: "Pick follows Y",
                        disabled: anchor_locked,
                        checked: if current.follow.y { CheckboxState::Checked } else { CheckboxState::Unchecked },
                        on_checked_change: move |next| draft.write().follow.y = next == CheckboxState::Checked,
                    }
                    CheckboxField {
                        inline: true,
                        label: "Rotation",
                        id: "pick-follow-rotation",
                        aria_label: "Pick follows rotation",
                        disabled: anchor_locked,
                        checked: if current.follow.rotation { CheckboxState::Checked } else { CheckboxState::Unchecked },
                        on_checked_change: move |next| draft.write().follow.rotation = next == CheckboxState::Checked,
                    }
                }
                Button {
                    button_type: "button",
                    variant: ButtonVariant::Secondary,
                    disabled: anchor_locked,
                    onclick: {
                        let commit = commit_anchor_pick.clone();
                        let mut error = error;
                        let anchor_choices = anchor_choices.clone();
                        move |_| {
                            let current = draft.read().clone();
                            let Some(choice) = anchor_choices
                                .iter()
                                .find(|choice| choice.matrix_id == current.matrix_id) else {
                                error.set(Some("Choose an anchor matrix.".to_owned()));
                                return;
                            };
                            let (Ok(row), Ok(column)) = (
                                current.row.trim().parse::<u32>(),
                                current.column.trim().parse::<u32>(),
                            ) else {
                                error.set(Some("Enter a finite anchor row and column.".to_owned()));
                                return;
                            };
                            if row == 0 || row > choice.rows || column == 0 || column > choice.columns {
                                error
                                    .set(
                                        Some(
                                            format!(
                                                "Row and column must fit {} ({} rows, {} columns).",
                                                choice.matrix_name,
                                                choice.rows,
                                                choice.columns,
                                            ),
                                        ),
                                    );
                                return;
                            }
                            error.set(None);
                            commit(current.matrix_id, row - 1, column - 1, current.follow);
                        }
                    },
                    "Pick anchor key"
                }
            }
                }
            }
        }
    }
}
