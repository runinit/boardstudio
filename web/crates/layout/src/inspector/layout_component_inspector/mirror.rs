use super::*;
use boardstudio_web_ui_shared::inspector_primitives::SubSection;

pub(super) fn mirror_controls(
    owner: &LayoutComponentInspectorOwner,
    relations: &ComponentRelations,
    on_action: EventHandler<LayoutComponentInspectorAction>,
) -> Element {
    let part_id = owner.part_id.clone();
    let mirrored_half_action = |state| {
        let mirrored_half = relations.mirrored_half.clone();
        let owner = owner.clone();
        let action = on_action;
        move |_| {
            if let Some(mirrored_half) = mirrored_half.as_ref() {
                action.call(LayoutComponentInspectorAction::SetMirroredHalfState {
                    owner: owner.clone(),
                    pair_id: mirrored_half.pair_id.clone(),
                    mirror_id: mirrored_half.mirror_id.clone(),
                    state,
                });
            }
        }
    };

    rsx! {
        if let Some(mirrored) = relations.part_mirror {
            SubSection {
                title: "Mirrored half".to_owned(),
                badge: if mirrored { "Both halves" } else { "Local" },
                badge_tone: if mirrored { StatusBadgeTone::Ready } else { StatusBadgeTone::Neutral },
                CheckboxField {
                    inline: true,
                    id: "component-inspector-part-mirror",
                    label: "Mirror on both halves",
                    aria_label: "Mirror on both halves",
                    checked: if mirrored { CheckboxState::Checked } else { CheckboxState::Unchecked },
                    on_checked_change: {
                        let action = on_action;
                        let owner = owner.clone();
                        move |next| {
                            action
                                .call(LayoutComponentInspectorAction::SetPartMirrored {
                                    owner: owner.clone(),
                                    part_id: part_id.clone(),
                                    mirrored: next == CheckboxState::Checked,
                                })
                        }
                    },
                }
                p { class: "od-hint m-0",
                    "A mirrored part edits both halves together and stops at the split axis."
                }
            }
        } else if let Some(mirrored_half) = relations.mirrored_half.as_ref() {
            SubSection {
                title: "Mirrored half".to_owned(),
                badge: match mirrored_half.state {
                    HalfExceptionState::Linked => "Linked",
                    HalfExceptionState::Local => "Local",
                    HalfExceptionState::Omitted => "Omitted",
                },
                badge_tone: match mirrored_half.state {
                    HalfExceptionState::Linked => StatusBadgeTone::Ready,
                    HalfExceptionState::Local | HalfExceptionState::Omitted => StatusBadgeTone::Warn,
                },
                p { class: "od-hint m-0", "This part's state on the mirrored half." }
                div { class: "flex flex-wrap gap-1.5",
                    Button {
                        variant: ButtonVariant::Secondary,
                        id: "component-inspector-mirrored-half-local",
                        button_type: "button",
                        disabled: mirrored_half.state == HalfExceptionState::Local,
                        onclick: mirrored_half_action(HalfExceptionState::Local),
                        "Make local"
                    }
                    Button {
                        variant: ButtonVariant::Secondary,
                        id: "component-inspector-mirrored-half-omit",
                        button_type: "button",
                        disabled: mirrored_half.state == HalfExceptionState::Omitted,
                        onclick: mirrored_half_action(HalfExceptionState::Omitted),
                        "Omit"
                    }
                    Button {
                        variant: ButtonVariant::Secondary,
                        id: "component-inspector-mirrored-half-rejoin",
                        button_type: "button",
                        disabled: mirrored_half.state == HalfExceptionState::Linked,
                        onclick: mirrored_half_action(HalfExceptionState::Linked),
                        "Rejoin"
                    }
                }
            }
        }
    }
}
