use super::*;

// Interpolated (dynamic) below so native VirtualDom assertions can observe
// it: static template text never appears in the mutation log.
const PORT_FLUSH_HINT: &str = "Its port edge is held flush with the board outline when its pads and holes stay inside; a custom part edge margin overrides that.";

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
                    if placement.has_port_interfaces && outline.margin.is_none() {
                        p { class: "od-hint m-0",
                            "{PORT_FLUSH_HINT}"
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

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::{SessionEpoch, SnapshotToken};

    fn owner() -> LayoutComponentInspectorOwner {
        LayoutComponentInspectorOwner {
            scope: Scope {
                session_epoch: SessionEpoch(1),
                scope_epoch: 0,
                document_id: "doc".into(),
                board_id: "board".into(),
                instance_id: None,
            },
            snapshot_token: SnapshotToken(1),
            revision: 1,
            context_generation: 1,
            part_id: "part".into(),
            selected_part_ids: vec!["part".into()],
        }
    }

    #[derive(Clone, PartialEq, Props)]
    struct FixtureProps {
        margin: Option<f64>,
        has_port_interfaces: bool,
    }

    #[component]
    fn fixture(props: FixtureProps) -> Element {
        let owner = owner();
        let placement = ComponentPosition {
            position: Vec2 { x: 1.0, y: 2.0 },
            outline: PartOutline {
                excluded: false,
                margin: props.margin,
                allow_body_overhang: false,
            },
            has_port_interfaces: props.has_port_interfaces,
        };
        let identity: ComponentInspectorDraftOwner = (
            owner.scope.clone(),
            owner.context_generation,
            owner.part_id.clone(),
            owner.selected_part_ids.clone(),
        );
        let display = props.margin.map(|v| v.to_string()).unwrap_or_default();
        outline_controls(
            &owner,
            &placement,
            false,
            EventHandler::new(|_| {}),
            use_signal(|| None::<String>),
            MarginDraft {
                signal: use_signal(|| None::<ComponentInspectorDraftEntry>),
                identity: &identity,
                display: &display,
            },
        )
    }

    fn rendered(props: FixtureProps) -> String {
        let mut dom = VirtualDom::new_with_props(fixture, props);
        format!("{:?}", dom.rebuild_to_vec())
    }

    #[test]
    fn port_flush_hint_shows_only_on_board_margin_with_port_interfaces() {
        let board_margin = rendered(FixtureProps {
            margin: None,
            has_port_interfaces: true,
        });
        assert!(board_margin.contains("Use board margin"));
        for fragment in ["held flush", "overrides that"] {
            assert!(board_margin.contains(fragment), "missing {fragment}");
        }
        let custom_margin = rendered(FixtureProps {
            margin: Some(1.5),
            has_port_interfaces: true,
        });
        assert!(!custom_margin.contains("held flush"));
        let no_ports = rendered(FixtureProps {
            margin: None,
            has_port_interfaces: false,
        });
        assert!(!no_ports.contains("held flush"));
    }
}
