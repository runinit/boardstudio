use super::CaseActions;
use super::CaseTransientView;
use super::actions::use_case_actions;
use crate::runtime::MechanicalPackageScope;
use boardstudio_web_ui_model::mechanical_export::MechanicalExportOptions;
use boardstudio_web_ui_shared::inspector_primitives::StatusBadge;
use boardstudio_web_ui_shared::ui::{
    button::{Button, ButtonVariant},
    checkbox::{Checkbox, CheckboxState},
    field::FieldLabel,
};
use boardstudio_web_ui_shared::viewport_3d::{
    AssemblyView, CameraViewPreset, RenderMode, Viewport3dControlBridge,
};
use dioxus::prelude::*;

/// Dedicated leaf component for the Case toolbar's Display shelf.
///
/// Isolates the `CaseTransientView` subscription from `CaseWorkspace` so
/// toggling assembly/display modes or dragging Section/Explode sliders never
/// re-renders `CaseWorkspace` or `MechanicalSettings`.
#[component]
pub(super) fn CaseDisplayShelf(has_generated_bodies: bool) -> Element {
    use boardstudio_web_ui_shared::stage_toolbar::{stage_choice_shelf, stage_separator};
    let case_transient = try_use_context::<CaseTransientView>().map(|slot| slot.0);
    let display_state = use_memo(move || {
        case_transient.map(|transient| {
            let view = transient();
            (view.assembly, view.mode, view.show_hidden)
        })
    });
    let on_assembly = use_callback(move |assembly: AssemblyView| {
        if let Some(mut transient) = case_transient
            && transient.peek().assembly != assembly
        {
            transient.with_mut(|state| state.assembly = assembly);
        }
    });
    let on_mode = use_callback(move |mode: RenderMode| {
        if let Some(mut transient) = case_transient
            && transient.peek().mode != mode
        {
            transient.with_mut(|state| state.mode = mode);
        }
    });
    let (Some(mut transient), Some((assembly, mode, show_hidden))) =
        (case_transient, display_state())
    else {
        return rsx! {};
    };
    rsx! {
        if has_generated_bodies {
            {stage_choice_shelf(
                "Mechanical assembly view",
                Some(assembly),
                &[
                    ("Assembled", AssemblyView::Assembled),
                    ("Exploded", AssemblyView::Exploded),
                    ("Section", AssemblyView::Section),
                ],
                on_assembly,
            )}
            {stage_separator()}
        }
        {stage_choice_shelf(
            "Display mode",
            Some(mode),
            &[
                ("Shaded", RenderMode::Shaded),
                ("Wireframe", RenderMode::Wireframe),
                ("Hybrid", RenderMode::Hybrid),
            ],
            on_mode,
        )}
        {stage_separator()}
        button {
            r#type: "button",
            class: "layout-toolbar-control",
            aria_label: "Show hidden lines",
            aria_pressed: show_hidden,
            onclick: move |_| transient.with_mut(|state| state.show_hidden = !state.show_hidden),
            "Hidden"
        }
    }
}

/// Unified trigger-row + second-row shelf toolbar for the Case workspace
/// (`Display > | Build > | Camera >`). Takes the workspace-computed
/// [`CaseActions`] by reference (single compute in `CaseWorkspace`); the
/// automatic-generation effect stays solely in `CasePanel`.
pub(crate) fn use_case_toolbar_parts(
    visible: bool,
    actions: Option<&CaseActions>,
    edit_groups: &[usize],
) -> boardstudio_web_ui_shared::stage_toolbar::StageToolbarParts {
    use boardstudio_web_ui_shared::stage_toolbar::{
        StageToolbarConfig, StageToolbarGroup, render_stage_toolbar, stage_separator,
        use_stage_toolbar_state,
    };
    let bridge = try_use_context::<Viewport3dControlBridge>();
    let edit_mode =
        try_use_context::<crate::workspace::CaseWorkspaceState>().map(|s| s.edit_mode());
    let toolbar_state = use_stage_toolbar_state(visible);
    let Some(actions) = actions else {
        return (rsx! {}, None, false);
    };
    let has_generated_bodies = actions
        .current_scene
        .as_ref()
        .is_some_and(|scene| scene.result.bodies.iter().any(|body| body.id != "pcb"));
    let active_group = toolbar_state.active();
    let shelf_content = match active_group {
        Some("display") => rsx! {
            CaseDisplayShelf { has_generated_bodies }
        },
        Some("build") => rsx! {
            CaseBuildControls { actions: actions.clone(), shelf: true }
            {stage_separator()}
            crate::case_collision::CaseCollisionChecks {}
        },
        Some("camera") => {
            if let Some(bridge) = bridge.clone() {
                let camera_active = bridge.is_active();
                rsx! {
                    div { class: "layout-toolbar-controls", role: "group", aria_label: "Assembly camera",
                        for (preset, short) in [
                            (CameraViewPreset::Isometric, "Iso"),
                            (CameraViewPreset::Top, "Top"),
                            (CameraViewPreset::Bottom, "Bottom"),
                        ] {
                            {
                                let bridge_cam = bridge.clone();
                                rsx! {
                                    button {
                                        key: "{preset.as_str()}",
                                        r#type: "button",
                                        class: "layout-toolbar-control",
                                        aria_label: preset.label(),
                                        disabled: !camera_active,
                                        onclick: move |_| { let _ = bridge_cam.view(preset); },
                                        "{short}"
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                rsx! {}
            }
        }
        _ => rsx! {},
    };
    let (badge, badge_tone) = actions.build_badge();
    let on_generate = actions.on_generate;
    let on_cancel = actions.on_cancel;
    let trailing = Some(rsx! {
        div { class: "ml-auto flex flex-none items-center gap-1.5",
            if let Some(mut edit_mode) = edit_mode
                && !edit_groups.is_empty()
            {
                div { class: "layout-toolbar-controls", role: "group", aria_label: "Edit mode",
                    for &group in edit_groups {
                        if let Some(label) = match group {
                            0 => Some("Edit gaskets"),
                            1 => Some("Edit mounts"),
                            2 => Some("Edit battery"),
                            _ => None,
                        } {
                            {
                                let bridge_edit = bridge.clone();
                                let active = edit_mode() == Some(group);
                                rsx! {
                                    button {
                                        key: "{group}",
                                        r#type: "button",
                                        class: "layout-toolbar-control",
                                        aria_label: label,
                                        aria_pressed: active,
                                        onclick: move |_| {
                                            let next = (edit_mode() != Some(group)).then_some(group);
                                            edit_mode.set(next);
                                            if next.is_some()
                                                && let Some(bridge) = &bridge_edit
                                            {
                                                let _ = bridge.view(CameraViewPreset::Top);
                                            }
                                        },
                                        "{label}"
                                    }
                                }
                            }
                        }
                    }
                }
                {stage_separator()}
            }
            div { class: "flex flex-none items-center gap-1.5", "aria-label": "Build readiness",
                StatusBadge { label: badge, tone: badge_tone }
                if actions.generation_busy {
                    button {
                        r#type: "button",
                        class: "layout-toolbar-control",
                        onclick: move |_| on_cancel.call(()),
                        "Cancel"
                    }
                } else {
                    button {
                        r#type: "button",
                        class: "layout-toolbar-control",
                        disabled: !actions.generation_ready,
                        onclick: move |_| on_generate.call(()),
                        if actions.has_reusable_result { "Regenerate" } else { "Generate" }
                    }
                }
            }
        }
    });
    render_stage_toolbar(StageToolbarConfig {
        group_id: None,
        shelf_id: "m1-case-toolbar-shelf",
        aria_label: "Case commands".to_owned(),
        groups: vec![
            StageToolbarGroup::new("display", "m1-case-display-trigger", "Display"),
            StageToolbarGroup::new("build", "m1-case-build-trigger", "Build"),
            StageToolbarGroup::new("camera", "m1-case-camera-trigger", "Camera"),
        ],
        active_group,
        on_toggle: toolbar_state.on_toggle,
        on_close: toolbar_state.on_close,
        leading: None,
        trailing,
        shelf_content,
        visible,
    })
}

#[component]
fn MechanicalExportButtons(
    exports: MechanicalExportOptions,
    export_current: bool,
    on_export: Callback<MechanicalPackageScope>,
) -> Element {
    rsx! {
        for (scope, label) in [
            (MechanicalPackageScope::Jlc3dpStl, "JLC3DP STLs"),
            (MechanicalPackageScope::JlcCncStep, "JLCCNC STEPs"),
            (MechanicalPackageScope::Full, "Full package"),
        ] {
            {
                let readiness = exports.readiness(scope);
                let reason = readiness.reason(scope);
                rsx! {
                    span { key: "{label}", title: reason,
                        Button { variant: ButtonVariant::Ghost, class: "layout-toolbar-control",
                            disabled: !export_current || !readiness.ready(),
                            onclick: move |_| on_export.call(scope), "{label}" }
                        if let Some(reason) = reason.filter(|_| !readiness.ready() && !exports.needs_pcb_holes()) {
                            span { class: "sr-only", "{label}: {reason}" }
                        }
                    }
                }
            }
        }
        if exports.needs_pcb_holes() {
            crate::mechanical_settings::SavePcbMountingHoles {}
        }
    }
}

#[component]
fn CaseBuildControls(actions: CaseActions, #[props(default)] shelf: bool) -> Element {
    let live_preview_id = format!("case-live-preview-{}", dioxus::core::current_scope_id().0);
    let on_toggle = actions.on_toggle_live_preview;
    let on_generate = actions.on_generate;
    let on_cancel = actions.on_cancel;
    let checked = if actions.generation_enabled {
        CheckboxState::Checked
    } else {
        CheckboxState::Unchecked
    };
    let label_class = if shelf {
        "flex flex-none items-center gap-1.5 text-xs whitespace-nowrap text-muted-foreground [@media(pointer:coarse)]:min-h-11"
    } else {
        "mx-1.5 flex flex-none items-center gap-1.5 text-xs whitespace-nowrap text-muted-foreground [@media(pointer:coarse)]:min-h-11"
    };
    let toggle = rsx! {
        FieldLabel { class: label_class, html_for: live_preview_id.clone(),
            Checkbox {
                id: live_preview_id,
                aria_label: "Live preview",
                checked: Some(checked),
                on_checked_change: move |state: CheckboxState| on_toggle.call(state),
            }
            span { "Live preview" }
        }
    };
    rsx! {
        if shelf {
            div { class: "lane-custom", {toggle} }
            span { class: "layout-toolbar-sep", "aria-hidden": "true" }
        } else {
            {toggle}
        }
        button {
            r#type: "button",
            class: "layout-toolbar-control",
            disabled: !actions.generation_ready || actions.generation_busy,
            onclick: move |_| on_generate.call(()),
            "Update preview"
        }
        button {
            r#type: "button",
            class: "layout-toolbar-control",
            disabled: !actions.generation_busy,
            onclick: move |_| on_cancel.call(()),
            "Cancel"
        }
        if let Some(exports) = actions.mechanical_exports {
            MechanicalExportButtons { exports, export_current: actions.export_current, on_export: actions.on_export }
        }
    }
}

/// Inline build strip shown only when the Setup Guide covers the main stage toolbar.
#[component]
pub fn CaseToolbar() -> Element {
    let Some(actions) = use_case_actions() else {
        return rsx! {};
    };
    rsx! {
        div { class: "flex min-w-0 flex-1 flex-nowrap items-center gap-2", "data-workspace-toolbar": "case",
            CaseBuildControls { actions }
        }
    }
}
