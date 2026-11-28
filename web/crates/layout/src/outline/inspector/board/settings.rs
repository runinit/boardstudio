use super::*;
use boardstudio_web_ui_shared::inspector_fields::SelectField;

pub(super) fn outline_settings(
    view: &BoardInspectorView,
    active_ownership: OutlineVersionOwnership,
) -> Element {
    let session = &view.outline.session;
    let versions = &view.outline.versions;
    let settings = &view.outline.settings;
    let corner_selection = view.corner_selection;
    let enabled = session.enabled;
    // Margin, bridge width and cleanup belong to an envelope, which Generated and a linked
    // refinement have and an edited (fixed) copy does not.
    let envelope_editable = active_ownership != OutlineVersionOwnership::Edited;
    let size_label: &'static str = match settings.settings.corners {
        CornerStyle::Fillet => "Fillet radius",
        _ => "Chamfer size",
    };
    rsx! {
        if versions.has_generated || versions.active_version_id.is_some() {
            {
                let id = format!("layout-choice-{}-Outline-corners", dioxus::core::current_scope_id().0);
                rsx! {
                    SelectField::<String> {
                        id, label: "Corners", aria_label: "Outline corners",
                        value: corner_selection().unwrap_or_default(), disabled: !enabled,
                        options: vec![("sharp".into(), "Sharp".into()), ("fillet".into(), "Fillet".into()), ("chamfer".into(), "Chamfer".into())],
                        on_commit: commit_setting(
                            session.clone(),
                            |choice: String| match choice.as_str() {
                                "fillet" => OutlineEdit::SetCorners(CornerStyle::Fillet),
                                "chamfer" => OutlineEdit::SetCorners(CornerStyle::Chamfer),
                                _ => OutlineEdit::SetCorners(CornerStyle::Sharp),
                            },
                        ),
                    }
                }
            }
            if settings.settings.corners != CornerStyle::Sharp {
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
            if versions.active_version_id.is_none() && !settings.gaps.is_empty() {
                fieldset {
                    class: "m-0 grid min-w-0 gap-[9px] border border-border p-2.5 text-foreground [&_legend]:px-1 [&_legend]:font-semibold [&>p]:m-0 [&>p]:text-xs [&>p]:text-muted-foreground",
                    disabled: !enabled,
                    legend { "Gap repair" }
                    p {
                        "Keep gap preserves an intentional recess and follows its source components."
                    }
                    for (index, gap) in settings.gaps.iter().enumerate() {
                        div { class: "flex items-center justify-between gap-2",
                            Button { variant: ButtonVariant::Secondary,
    class: "flex-1 text-left",
    button_type: "button",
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
                                    Label { html_for: check_id.clone(), class: "grid grid-cols-[auto_minmax(0,1fr)] items-center gap-[5px] text-xs text-foreground",
                                        Checkbox {
                                            id: check_id.clone(),
                                            aria_label: "Keep gap {index + 1}",
                                            checked: Some(
                                                if gap.protected {
                                                    CheckboxState::Checked
                                                } else {
                                                    CheckboxState::Unchecked
                                                },
                                            ),
                                            on_checked_change: {
                                                let gap_id = gap.id.clone();
                                                commit_setting(
                                                    session.clone(),
                                                    move |checked: CheckboxState| {
                                                        OutlineEdit::SetProtectedGap {
                                                            gap_id: gap_id.clone(),
                                                            protected: bool::from(checked),
                                                        }
                                                    },
                                                )
                                            },
                                            disabled: !enabled,
                                        }
                                        span { "Keep gap" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            fieldset { class: "m-0 grid min-w-0 gap-[9px] border border-border p-2.5 text-foreground [&_legend]:px-1 [&_legend]:font-semibold [&>p]:m-0 [&>p]:text-xs [&>p]:text-muted-foreground", disabled: !enabled,
                legend { "Advanced cleanup and clearance" }
                if envelope_editable {
                    {
                        let check_id = format!(
                            "layout-check-{}-{}",
                            dioxus::core::current_scope_id().0,
                            ("Automatic gap cleanup").replace(' ', "-"),
                        );
                        rsx! {
                            Label { html_for: check_id.clone(), class: "grid grid-cols-[auto_minmax(0,1fr)] items-center gap-[5px] text-xs text-foreground",
                                Checkbox {
                                    id: check_id.clone(),
                                    aria_label: "Automatic gap cleanup",
                                    checked: Some(
                                        if settings.repair.enabled {
                                            CheckboxState::Checked
                                        } else {
                                            CheckboxState::Unchecked
                                        },
                                    ),
                                    on_checked_change: commit_setting(
                                        session.clone(),
                                        |checked: CheckboxState| {
                                            OutlineEdit::SetRepairEnabled(bool::from(checked))
                                        },
                                    ),
                                    disabled: !enabled,
                                }
                                span { "Automatic cleanup" }
                            }
                        }
                    }
                    {
                        let style_id = format!(
                            "layout-choice-{}-Outline-cleanup-style",
                            dioxus::core::current_scope_id().0
                        );
                        let style_value = match settings.repair.style {
                            boardstudio_model::model::OutlineCleanupStyle::Cohesive => "cohesive",
                            boardstudio_model::model::OutlineCleanupStyle::Stepped => "stepped",
                        };
                        let join_id = format!(
                            "layout-choice-{}-Outline-gap-join",
                            dioxus::core::current_scope_id().0
                        );
                        let join_value = match settings.repair.gap_join {
                            boardstudio_model::model::OutlineGapJoin::Round => "round",
                            boardstudio_model::model::OutlineGapJoin::Bevel => "bevel",
                        };
                        rsx! {
                            SelectField::<String> {
                                id: style_id,
                                label: "Cleanup style",
                                aria_label: "Cleanup style",
                                value: style_value.to_owned(),
                                disabled: !enabled,
                                options: vec![
                                    ("cohesive".into(), "Cohesive".into()),
                                    ("stepped".into(), "Stepped".into()),
                                ],
                                on_commit: commit_setting(
                                    session.clone(),
                                    |choice: String| match choice.as_str() {
                                        "stepped" => OutlineEdit::SetRepairStyle(
                                            boardstudio_model::model::OutlineCleanupStyle::Stepped,
                                        ),
                                        _ => OutlineEdit::SetRepairStyle(
                                            boardstudio_model::model::OutlineCleanupStyle::Cohesive,
                                        ),
                                    },
                                ),
                            }
                            SelectField::<String> {
                                id: join_id,
                                label: "Gap fill corners",
                                aria_label: "Gap fill corners",
                                value: join_value.to_owned(),
                                disabled: !enabled,
                                options: vec![
                                    ("round".into(), "Round".into()),
                                    ("bevel".into(), "Bevel".into()),
                                ],
                                on_commit: commit_setting(
                                    session.clone(),
                                    |choice: String| match choice.as_str() {
                                        "bevel" => OutlineEdit::SetRepairGapJoin(
                                            boardstudio_model::model::OutlineGapJoin::Bevel,
                                        ),
                                        _ => OutlineEdit::SetRepairGapJoin(
                                            boardstudio_model::model::OutlineGapJoin::Round,
                                        ),
                                    },
                                ),
                            }
                        }
                    }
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
                p {
                    "Support and clearance findings block affected fabrication exports. Editing and project saving stay available."
                }
                if versions.active_version_id.is_none() {
                    for (index, gap) in settings.repair.keep_gaps.iter().enumerate() {
                        Button { variant: ButtonVariant::Secondary,
    class: "min-h-8 justify-self-start",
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
}
