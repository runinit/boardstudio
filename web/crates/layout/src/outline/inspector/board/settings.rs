use super::*;
use boardstudio_model::model::{OutlineGap, OutlineRepairSettings, ProtectedOutlineGap};
use boardstudio_web_ui_shared::inspector_fields::NumericField;

// Hint copy interpolated (dynamic) below so native VirtualDom assertions can
// observe it: static template text never appears in the mutation log.
const MIRRORED_GAP_HINT: &str = "Keeping a gap applies to both mirrored halves.";
const CLEANUP_STYLE_HINT: &str = "Cohesive smooths staggered steps and valleys into a flowing perimeter; Stepped preserves outer key steps and only fills deep enclosed pockets.";
const GAP_FILL_SHAPE_HINT: &str = "Round blends fills with a curved tangent, Bevel with a straight diagonal chord; unlike Corners it only shapes automatic gap fills.";
const FABRICATION_CLEARANCE_HINT: &str =
    "Governs pad and drill edge-clearance validation, not gap bridging.";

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
    // Keep gap only means something while automatic cleanup runs; "Maximum gap span",
    // which drives this list, hides with it.
    if !(versions.has_generated || versions.active_version_id.is_some())
        || versions.active_version_id.is_some()
        || !settings.repair.enabled
        || settings.gaps.is_empty()
    {
        return None;
    }
    let shares_mirrored_gaps = settings.shares_mirrored_gaps;
    Some(rsx! {
        div { class: "grid min-w-0 gap-2",
            p { class: "od-hint m-0",
                "Keep gap preserves an intentional recess and follows its source components."
            }
            if shares_mirrored_gaps {
                p { class: "od-hint m-0",
                    "{MIRRORED_GAP_HINT}"
                }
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

/// Protected gaps whose detected gap is gone: the Gap repair list already
/// covers every live gap with a Keep gap toggle (including keeps that still
/// protect a re-detected gap through region overlap and so appear in its
/// `protected_ids`), so only these orphans need a fallback remove control.
pub(super) fn orphaned_keep_gaps<'a>(
    repair: &'a OutlineRepairSettings,
    gaps: &[OutlineGap],
) -> Vec<&'a ProtectedOutlineGap> {
    repair
        .keep_gaps
        .iter()
        .filter(|kept| {
            !gaps
                .iter()
                .any(|gap| gap.id == kept.id || gap.protected_ids.contains(&kept.id))
        })
        .collect()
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
    let cleanup_details = settings.repair.enabled;
    let orphaned = orphaned_keep_gaps(&settings.repair, &settings.gaps);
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
                if cleanup_details {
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
                        p { class: "od-hint m-0",
                            "{CLEANUP_STYLE_HINT}"
                        }
                    }
                    SubSection { title: "Gap fill shape".to_owned(),
                        ChoiceRow::<OutlineGapJoin> {
                            aria_label: "Gap fill shape".to_owned(),
                            value: settings.repair.gap_join,
                            choice_style: ChoiceStyle::Mode,
                            disabled: !enabled,
                            options: vec![
                                (OutlineGapJoin::Round, "Round".to_owned()),
                                (OutlineGapJoin::Bevel, "Bevel".to_owned()),
                            ],
                            on_select: commit_setting(session.clone(), OutlineEdit::SetRepairGapJoin),
                        }
                        p { class: "od-hint m-0",
                            "{GAP_FILL_SHAPE_HINT}"
                        }
                    }
                }
            }
            if cleanup_details {
                div { class: "od-field-row",
                    if envelope_editable {
                        OutlineDimension {
                            label: "Maximum gap span",
                            value: settings.repair.maximum_gap_span,
                            minimum: 0.0,
                            editable: enabled,
                            description: "The widest recess automatic cleanup will bridge.",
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
                }
            }
            SubSection { title: "Fabrication clearance".to_owned(),
                p { class: "od-hint m-0",
                    "{FABRICATION_CLEARANCE_HINT}"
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
                for (index, gap) in orphaned.iter().enumerate() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::state::{
        OutlineCanvasUi, OutlineGeometryData, OutlineInspectorData, OutlineRuntimeHandle,
        OutlineSession, OutlineSettingsData, OutlineUiState, OutlineVersionUi, OutlineVersionsView,
    };
    use boardstudio_application::{Scope, SessionEpoch, SnapshotToken};
    use boardstudio_model::model::OutlineSettings;
    use boardstudio_web_ui_model::Workspace;

    fn repair(enabled: bool) -> OutlineRepairSettings {
        OutlineRepairSettings {
            enabled,
            ..OutlineRepairSettings::default()
        }
    }

    fn gap(id: &str, protected: bool) -> OutlineGap {
        OutlineGap {
            id: id.into(),
            feature_id: "feature".into(),
            span: 4.0,
            points: vec![],
            protected,
            protected_ids: vec![],
        }
    }

    fn kept(id: &str) -> ProtectedOutlineGap {
        ProtectedOutlineGap {
            id: id.into(),
            points: vec![],
        }
    }

    #[derive(Clone, PartialEq, Props)]
    struct FixtureProps {
        repair: OutlineRepairSettings,
        gaps: Vec<OutlineGap>,
        shares_mirrored_gaps: bool,
        gap_repair: bool,
    }

    #[component]
    fn fixture(props: FixtureProps) -> Element {
        let runtime =
            use_hook(|| crate::runtime::Runtime::new().expect("headless runtime initializes"));
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "doc".into(),
            board_id: "board".into(),
            instance_id: None,
        };
        let view = BoardInspectorView {
            outline: OutlineInspectorData {
                session: OutlineSession {
                    runtime: OutlineRuntimeHandle::new(runtime),
                    ui: OutlineUiState {
                        editing_points: use_signal(|| false),
                        drawing_operation: use_signal(|| None::<OutlineDrawTool>),
                        version_ui: use_signal(OutlineVersionUi::default),
                        canvas_ui: use_signal(OutlineCanvasUi::default),
                    },
                    selected_context: use_signal(|| None::<crate::objects::ScopedTreeContext>),
                    workspace: use_signal(|| Workspace::Layout),
                    board_id: "board".into(),
                    board_name: "Board".into(),
                    enabled: true,
                    feedback: None,
                    selection_context: crate::objects::TreeContext::Outline {
                        board_id: "board".into(),
                    },
                    scope,
                    token: SnapshotToken(1),
                    revision: 1,
                    generation: 0,
                },
                versions: OutlineVersionsView {
                    version_name: "Generated".into(),
                    active_version_id: None,
                    has_generated: true,
                    versions: vec![],
                },
                geometry: OutlineGeometryData {
                    contours: vec![],
                    perimeter: None,
                    snap_paths: vec![],
                    geometry_features: vec![],
                    connections: vec![],
                    connection_feature: None,
                    outline_parts: vec![],
                },
                settings: OutlineSettingsData {
                    settings: OutlineSettings::default(),
                    repair: props.repair.clone(),
                    envelope_margin: Some(2.0),
                    gaps: props.gaps.clone(),
                    shares_mirrored_gaps: props.shares_mirrored_gaps,
                },
            },
            draft_serial: use_signal(|| 0u64),
            active_selection: use_memo(|| None::<String>),
            point_attachment: use_memo(|| None::<String>),
        };
        if props.gap_repair {
            outline_gap_repair(&view).unwrap_or(rsx! {})
        } else {
            outline_cleanup_settings(&view, OutlineVersionOwnership::Generated)
        }
    }

    fn rendered(props: FixtureProps) -> String {
        let mut dom = VirtualDom::new_with_props(fixture, props);
        format!("{:?}", dom.rebuild_to_vec())
    }

    fn cleanup_props(repair: OutlineRepairSettings) -> FixtureProps {
        FixtureProps {
            repair,
            gaps: vec![],
            shares_mirrored_gaps: false,
            gap_repair: false,
        }
    }

    #[test]
    fn cleanup_sub_controls_hide_when_automatic_cleanup_is_unchecked() {
        let rendered = rendered(cleanup_props(repair(false)));
        for visible in [
            "Automatic cleanup",
            "Fabrication clearance",
            "PCB edge clearance",
            "not gap bridging",
        ] {
            assert!(rendered.contains(visible), "missing {visible}");
        }
        for hidden in [
            "Cleanup style",
            "Gap fill shape",
            "Gap fill corners",
            "Maximum gap span",
            "Minimum connection width",
            "flowing perimeter",
            "diagonal chord",
            "widest recess",
        ] {
            assert!(!rendered.contains(hidden), "leaked {hidden}");
        }
    }

    #[test]
    fn cleanup_details_show_labels_and_hints_when_automatic_cleanup_is_checked() {
        let rendered = rendered(cleanup_props(repair(true)));
        for visible in [
            "Cleanup style",
            "Gap fill shape",
            "Maximum gap span",
            "Minimum connection width",
            "Fabrication clearance",
            "PCB edge clearance",
            "flowing perimeter",
            "diagonal chord",
            "unlike Corners",
            "widest recess",
            "not gap bridging",
        ] {
            assert!(rendered.contains(visible), "missing {visible}");
        }
        assert!(
            !rendered.contains("Gap fill corners"),
            "the renamed gap-fill control keeps no legacy label"
        );
    }

    #[test]
    fn orphaned_keep_gaps_match_by_detected_gap_id() {
        let mut settings = repair(true);
        settings.keep_gaps = vec![kept("gap-a"), kept("stale")];
        let orphans = orphaned_keep_gaps(&settings, &[gap("gap-a", true)]);
        assert_eq!(
            orphans
                .iter()
                .map(|kept| kept.id.as_str())
                .collect::<Vec<_>>(),
            ["stale"]
        );
        assert!(
            orphaned_keep_gaps(&settings, &[gap("gap-a", true), gap("stale", true)]).is_empty()
        );
        // A keep that still protects a re-detected gap through overlap is live, not orphaned.
        let mut redetected = gap("gap-b", true);
        redetected.protected_ids = vec!["stale".into()];
        assert!(orphaned_keep_gaps(&settings, &[gap("gap-a", true), redetected]).is_empty());
    }

    #[test]
    fn only_orphaned_keep_gaps_render_a_fallback_remove_control() {
        let mut settings = repair(true);
        settings.keep_gaps = vec![kept("gap-a"), kept("stale")];
        let rendered = rendered(FixtureProps {
            repair: settings,
            gaps: vec![gap("gap-a", true)],
            shares_mirrored_gaps: false,
            gap_repair: false,
        });
        assert!(rendered.contains("Remove protected gap 1"));
        assert!(
            !rendered.contains("Remove protected gap 2"),
            "live gaps already have a Keep gap toggle"
        );
    }

    #[test]
    fn gap_repair_notes_the_shared_keep_on_mirrored_boards() {
        let props = |shares_mirrored_gaps: bool| FixtureProps {
            repair: repair(true),
            gaps: vec![gap("gap-a", false)],
            shares_mirrored_gaps,
            gap_repair: true,
        };
        let mirrored = rendered(props(true));
        assert!(mirrored.contains("Keep gap 1"));
        assert!(mirrored.contains("both mirrored halves"));
        let plain = rendered(props(false));
        assert!(plain.contains("Keep gap 1"));
        assert!(!plain.contains("both mirrored halves"));
    }

    #[test]
    fn gap_repair_list_hides_while_automatic_cleanup_is_off() {
        let rendered = rendered(FixtureProps {
            repair: repair(false),
            gaps: vec![gap("gap-a", false)],
            shares_mirrored_gaps: false,
            gap_repair: true,
        });
        assert!(!rendered.contains("Keep gap"));
    }
}
