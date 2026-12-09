use super::*;
use boardstudio_web_ui_shared::inspector_fields::NumericField;

pub(super) fn outline_primary_settings(
    view: &BoardInspectorView,
    active_ownership: OutlineVersionOwnership,
) -> Element {
    let session = &view.outline.session;
    let versions = &view.outline.versions;
    let settings = &view.outline.settings;
    let enabled = session.enabled;
    // Margin, bridge width and cleanup belong to an envelope, which Generated and a linked
    // refinement have and an edited (fixed) copy does not.
    let envelope_editable = active_ownership != OutlineVersionOwnership::Edited;
    let size_label: &'static str = match settings.settings.corners {
        CornerStyle::Fillet => "Fillet radius",
        _ => "Chamfer size",
    };
    let is_progressive = settings.settings.corners == CornerStyle::Progressive;
    let show_corner_size = settings.settings.corners != CornerStyle::Sharp && !is_progressive;
    let show_margin = envelope_editable && settings.envelope_margin.is_some();
    let progressive_radii = settings.settings.effective_progressive_radii();
    rsx! {
        if versions.has_generated || versions.active_version_id.is_some() {
            SubSection { title: "Corners".to_owned(),
                ChoiceRow::<CornerStyle> {
                    aria_label: "Outline corners".to_owned(),
                    value: settings.settings.corners,
                    choice_style: ChoiceStyle::Mode,
                    disabled: !enabled,
                    options: vec![
                        (CornerStyle::Sharp, "Sharp".to_owned()),
                        (CornerStyle::Fillet, "Fillet".to_owned()),
                        (CornerStyle::Progressive, "Progressive".to_owned()),
                        (CornerStyle::Chamfer, "Chamfer".to_owned()),
                    ],
                    on_select: commit_setting(session.clone(), OutlineEdit::SetCorners),
                }
            }
            if is_progressive {
                SubSection { title: "Fillet radii (mm)".to_owned(),
                    div { class: "grid min-w-0 gap-1.5",
                        p { class: "od-hint m-0",
                            "Tries each radius from largest to smallest until it fits each corner."
                        }
                        div { class: "outline-fillet-tiers",
                            for (index, radius) in progressive_radii.iter().copied().enumerate() {
                                div {
                                    key: "progressive-tier-{index}",
                                    class: "outline-fillet-tier",
                                    NumericField {
                                        label: format!("Tier {}", index + 1),
                                        value: radius,
                                        min: 0.0,
                                        step: 0.1,
                                        unit: "mm",
                                        disabled_reason: (!enabled).then(|| "Editing is unavailable".to_owned()),
                                        on_commit: {
                                            let session = session.clone();
                                            let mut radii = progressive_radii.clone();
                                            move |value: f64| {
                                                if let Some(slot) = radii.get_mut(index) {
                                                    *slot = value;
                                                    session.update(OutlineEdit::SetProgressiveRadii(radii.clone()));
                                                }
                                            }
                                        },
                                    }
                                    if progressive_radii.len() > 1 {
                                        Button {
                                            variant: ButtonVariant::Ghost,
                                            class: "outline-fillet-remove h-7 px-1.5 text-xs",
                                            aria_label: format!("Remove fillet tier {}", index + 1),
                                            disabled: !enabled,
                                            onclick: {
                                                let session = session.clone();
                                                let mut radii = progressive_radii.clone();
                                                move |_| {
                                                    if radii.len() > 1 {
                                                        radii.remove(index);
                                                        session.update(OutlineEdit::SetProgressiveRadii(radii.clone()));
                                                    }
                                                }
                                            },
                                            "×"
                                        }
                                    }
                                }
                            }
                        }
                        if progressive_radii.len() < 6 {
                            Button {
                                variant: ButtonVariant::Secondary,
                                class: "justify-self-start h-7 px-2 text-xs",
                                aria_label: "Add progressive fillet tier".to_owned(),
                                disabled: !enabled,
                                onclick: {
                                    let session = session.clone();
                                    let mut radii = progressive_radii.clone();
                                    move |_| {
                                        let next = radii
                                            .last()
                                            .copied()
                                            .map(|last| ((last * 0.5) * 2.0).round() * 0.5)
                                            .unwrap_or(1.0)
                                            .max(0.5);
                                        radii.push(next);
                                        session.update(OutlineEdit::SetProgressiveRadii(radii.clone()));
                                    }
                                },
                                "+ Add tier"
                            }
                        }
                    }
                }
            }
            if show_corner_size || show_margin || envelope_editable {
                div { class: "od-field-row",
                    if envelope_editable {
                        if let Some(margin) = settings.envelope_margin {
                            OutlineDimension {
                                label: "Outline margin",
                                value: margin,
                                minimum: 0.0,
                                editable: enabled,
                                on_commit: commit_setting(
                                    session.clone(),
                                    OutlineEdit::SetMargin,
                                ),
                            }
                        }
                    }
                    if show_corner_size {
                        OutlineDimension {
                            label: size_label,
                            value: settings.settings.size,
                            minimum: 0.0,
                            editable: enabled,
                            on_commit: commit_setting(
                                session.clone(),
                                OutlineEdit::SetSize,
                            ),
                        }
                    }
                    if envelope_editable {
                        OutlineDimension {
                            label: "Bridge width",
                            value: settings.settings.bridge_width,
                            minimum: 0.001,
                            editable: enabled,
                            on_commit: commit_setting(
                                session.clone(),
                                OutlineEdit::SetBridgeWidth,
                            ),
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn outline_gap_repair(view: &BoardInspectorView) -> Option<Element> {
    let session = &view.outline.session;
    let versions = &view.outline.versions;
    let settings = &view.outline.settings;
    let enabled = session.enabled;
    if !(versions.has_generated || versions.active_version_id.is_some())
        || versions.active_version_id.is_some()
        || settings.gaps.is_empty()
    {
        return None;
    }
    Some(rsx! {
        div { class: "grid min-w-0 gap-2",
            p { class: "od-hint m-0",
                "Keep gap preserves an intentional recess and follows its source components."
            }
            for (index, gap) in settings.gaps.iter().enumerate() {
                div { class: "flex items-center justify-between gap-2",
                    Button {
                        variant: ButtonVariant::Secondary,
                        class: "flex-1 justify-start text-left",
                        aria_label: "Show gap {index + 1}",
                        disabled: !enabled,
                        onclick: {
                            let session = session.clone();
                            let gap_id = gap.id.clone();
                            move |_| session.dispatch(OutlineActionKind::FocusGap {
                                gap_id: gap_id.clone(),
                            })
                        },
                        "Gap {index + 1} · {gap.span:.1} mm span"
                    }
                    {
                        let check_id = format!(
                            "layout-check-{}-{}",
                            dioxus::core::current_scope_id().0,
                            format!("Keep gap {}", index + 1).replace(' ', "-"),
                        );
                        rsx! {
                            CheckboxField {
                                id: check_id,
                                label: "Keep gap".to_owned(),
                                aria_label: Some(format!("Keep gap {}", index + 1)),
                                inline: true,
                                checked: if gap.protected {
                                    CheckboxState::Checked
                                } else {
                                    CheckboxState::Unchecked
                                },
                                disabled: !enabled,
                                on_checked_change: {
                                    let gap_id = gap.id.clone();
                                    commit_setting(
                                        session.clone(),
                                        move |checked: CheckboxState| OutlineEdit::SetProtectedGap {
                                            gap_id: gap_id.clone(),
                                            protected: bool::from(checked),
                                        },
                                    )
                                },
                            }
                        }
                    }
                }
            }
        }
    })
}

pub(super) fn outline_cleanup_settings(
    view: &BoardInspectorView,
    active_ownership: OutlineVersionOwnership,
) -> Element {
    let session = &view.outline.session;
    let versions = &view.outline.versions;
    let settings = &view.outline.settings;
    let enabled = session.enabled;
    let envelope_editable = active_ownership != OutlineVersionOwnership::Edited;
    rsx! {
        div { class: "grid min-w-0 gap-2.5",
            if envelope_editable {
                {
                    let check_id = format!(
                        "layout-check-{}-{}",
                        dioxus::core::current_scope_id().0,
                        ("Automatic gap cleanup").replace(' ', "-"),
                    );
                    rsx! {
                        CheckboxField {
                            id: check_id,
                            label: "Automatic cleanup".to_owned(),
                            aria_label: Some("Automatic gap cleanup".to_owned()),
                            inline: true,
                            checked: if settings.repair.enabled {
                                CheckboxState::Checked
                            } else {
                                CheckboxState::Unchecked
                            },
                            disabled: !enabled,
                            on_checked_change: commit_setting(
                                session.clone(),
                                |checked: CheckboxState| {
                                    OutlineEdit::SetRepairEnabled(bool::from(checked))
                                },
                            ),
                        }
                    }
                }
                SubSection { title: "Cleanup style".to_owned(),
                    ChoiceRow::<OutlineCleanupStyle> {
                        aria_label: "Cleanup style".to_owned(),
                        value: settings.repair.style,
                        choice_style: ChoiceStyle::Mode,
                        disabled: !enabled,
                        options: vec![
                            (OutlineCleanupStyle::Cohesive, "Cohesive".to_owned()),
                            (OutlineCleanupStyle::Stepped, "Stepped".to_owned()),
                        ],
                        on_select: commit_setting(session.clone(), OutlineEdit::SetRepairStyle),
                    }
                }
                SubSection { title: "Gap fill corners".to_owned(),
                    ChoiceRow::<OutlineGapJoin> {
                        aria_label: "Gap fill corners".to_owned(),
                        value: settings.repair.gap_join,
                        choice_style: ChoiceStyle::Mode,
                        disabled: !enabled,
                        options: vec![
                            (OutlineGapJoin::Round, "Round".to_owned()),
                            (OutlineGapJoin::Bevel, "Bevel".to_owned()),
                        ],
                        on_select: commit_setting(session.clone(), OutlineEdit::SetRepairGapJoin),
                    }
                }
            }
            div { class: "od-field-row",
                if envelope_editable {
                    OutlineDimension {
                        label: "Maximum gap span",
                        value: settings.repair.maximum_gap_span,
                        minimum: 0.0,
                        editable: enabled,
                        on_commit: commit_setting(
                            session.clone(),
                            OutlineEdit::SetMaximumGapSpan,
                        ),
                    }
                }
                OutlineDimension {
                    label: "Minimum connection width",
                    value: settings.repair.minimum_connection_width,
                    minimum: 0.0,
                    editable: enabled,
                    on_commit: commit_setting(
                        session.clone(),
                        OutlineEdit::SetMinimumConnectionWidth,
                    ),
                }
                OutlineDimension {
                    label: "PCB edge clearance",
                    value: settings.repair.edge_clearance,
                    minimum: 0.0,
                    editable: enabled,
                    on_commit: commit_setting(
                        session.clone(),
                        OutlineEdit::SetEdgeClearance,
                    ),
                }
            }
            p { class: "od-hint m-0",
                "Support and clearance findings block affected fabrication exports. Editing and project saving stay available."
            }
            if versions.active_version_id.is_none() {
                for (index, gap) in settings.repair.keep_gaps.iter().enumerate() {
                    Button {
                        variant: ButtonVariant::Secondary,
                        class: "justify-self-start",
                        aria_label: "Remove protected gap {index + 1}",
                        disabled: !enabled,
                        onclick: {
                            let gap_id = gap.id.clone();
                            let session = session.clone();
                            move |_| session.update(OutlineEdit::RemoveProtectedGap { gap_id: gap_id.clone() })
                        },
                        "Remove protected gap {index + 1}"
                    }
                }
            }
        }
    }
}
