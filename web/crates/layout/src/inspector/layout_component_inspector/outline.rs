use super::*;

pub(super) fn outline_controls(
    owner: &LayoutComponentInspectorOwner,
    placement: &ComponentPosition,
    locked: bool,
    on_action: EventHandler<LayoutComponentInspectorAction>,
    mut error: Signal<Option<String>>,
    draft: MarginDraft<'_>,
) -> Element {
    let outline = placement.outline.clone();
    let mut margin = draft.signal;
    let set_outline: Rc<dyn Fn(PartOutline)> = {
        let action = on_action;
        let owner = owner.clone();
        let submitted_draft = draft.display.to_owned();
        Rc::new(move |outline| {
            action.call(LayoutComponentInspectorAction::SetOutline {
                owner: owner.clone(),
                outline,
                submitted_draft: submitted_draft.clone(),
            })
        })
    };
    let tag_identity = draft.identity.clone();
    let accepted_margin = outline.margin.map(|v| v.to_string()).unwrap_or_default();
    let outline_custom = placement.outline.excluded
        || placement.outline.margin.is_some()
        || placement.outline.allow_body_overhang;
    rsx! {
        PanelAccordion {
            title: "Board outline".to_owned(),
            aria_label: "Board outline".to_owned(),
            badge: if placement.outline.excluded { "Excluded" } else { "Included" },
            badge_tone: if placement.outline.excluded { StatusBadgeTone::Warn } else { StatusBadgeTone::Neutral },
            default_open: outline_custom,
            div { class: "grid min-w-0 gap-2",
                CheckboxField {
                    inline: true,
                    label: "Include in outline",
                    id: "layout-outline-include",
                    aria_label: "Include in outline",
                    checked: if !placement.outline.excluded { CheckboxState::Checked } else { CheckboxState::Unchecked },
                    on_checked_change: {
                        let baseline = outline.clone();
                        let submit = set_outline.clone();
                        move |checked: CheckboxState| {
                            let mut outline = baseline.clone();
                            outline.excluded = !bool::from(checked);
                            submit(outline);
                        }
                    },
                    disabled: locked,
                }
                if !placement.outline.excluded {
                    CheckboxField {
                        inline: true,
                        label: "Use board margin",
                        id: "layout-outline-board-margin",
                        aria_label: "Use board margin",
                        checked: if placement.outline.margin.is_none() { CheckboxState::Checked } else { CheckboxState::Unchecked },
                        on_checked_change: {
                            let baseline = outline.clone();
                            let submit = set_outline.clone();
                            move |checked: CheckboxState| {
                                let mut outline = baseline.clone();
                                outline.margin = if bool::from(checked) { None } else { Some(0.0) };
                                margin.set(None);
                                submit(outline);
                            }
                        },
                        disabled: locked,
                    }
                    if outline.margin.is_some() {
                        NumericField {
                            id: "layout-outline-margin",
                            draft_owner: format!("{}-{}", owner.context_generation, owner.scope.scope_epoch),
                            label: "Part edge margin",
                            min: Some(0.0),
                            value: draft.display.parse::<f64>().unwrap_or_default(),
                            on_commit: {
                                let outline = outline.clone();
                                let save_outline = set_outline.clone();
                                let tag_identity = tag_identity.clone();
                                let accepted_margin = accepted_margin.clone();
                                move |value: f64| {
                                    let mut next = outline.clone();
                                    next.margin = Some(value);
                                    margin.set(Some(ComponentInspectorDraftEntry {
                                        owner: tag_identity.clone(),
                                        baseline: accepted_margin.clone(),
                                        text: value.to_string(),
                                    }));
                                    error.set(None);
                                    save_outline(next);
                                }
                            },
                        }
                    }
                }
                CheckboxField {
                    inline: true,
                    label: "Allow component body overhang",
                    id: "layout-outline-overhang",
                    aria_label: "Allow component body overhang",
                    checked: if placement.outline.allow_body_overhang { CheckboxState::Checked } else { CheckboxState::Unchecked },
                    on_checked_change: {
                        let baseline = outline.clone();
                        let submit = set_outline.clone();
                        move |checked: CheckboxState| {
                            let mut outline = baseline.clone();
                            outline.allow_body_overhang = bool::from(checked);
                            submit(outline);
                        }
                    },
                    disabled: locked,
                }
                p { class: "od-hint m-0",
                    "Pad and drill support remains required when a part is excluded or body overhang is allowed."
                }
            }
        }
    }
}
