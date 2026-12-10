use super::{actions::use_case_actions, *};
use boardstudio_web_ui_shared::tool_dock::{
    DockButton, DockDivider, DockIcon, DockMenu, DockMenuItem, DockPopover, ToolDock,
};

fn use_transient_setter<T: Copy + PartialEq + 'static>(
    case_transient: Option<Signal<TransientView>>,
    get: fn(&TransientView) -> T,
    set: fn(&mut TransientView, T),
) -> Callback<T> {
    use_callback(move |value: T| {
        if let Some(mut transient) = case_transient
            && get(&transient.peek()) != value
        {
            transient.with_mut(|state| set(state, value));
        }
    })
}

/// Dedicated leaf component for the Case dock's Display menu.
///
/// Isolates the `CaseTransientView` subscription from `CaseWorkspace` so
/// toggling assembly/display modes or dragging Section/Explode sliders never
/// re-renders `CaseWorkspace` or `MechanicalSettings`.
#[component]
fn CaseDisplayMenu(has_generated_bodies: bool) -> Element {
    let case_transient = try_use_context::<CaseTransientView>().map(|slot| slot.0);
    let display_state = use_memo(move || {
        case_transient.map(|transient| {
            let view = transient();
            (view.assembly, view.mode, view.show_hidden)
        })
    });
    let on_assembly = use_transient_setter(case_transient, |s| s.assembly, |s, v| s.assembly = v);
    let on_mode = use_transient_setter(case_transient, |s| s.mode, |s, v| s.mode = v);
    let (Some(mut transient), Some((assembly, mode, show_hidden))) =
        (case_transient, display_state())
    else {
        return rsx! {};
    };
    rsx! {
        DockMenu { id: "display", label: "Display".to_owned(), icon: DockIcon::Cube,
            if has_generated_bodies {
                for (label, value, icon) in [
                    ("Assembled", AssemblyView::Assembled, DockIcon::Cube),
                    ("Exploded", AssemblyView::Exploded, DockIcon::Explode),
                    ("Section", AssemblyView::Section, DockIcon::Ruler),
                ] {
                    DockMenuItem {
                        key: "{label}",
                        label: label.to_owned(),
                        checked: Some(assembly == value),
                        icon: Some(icon),
                        onclick: move |_| on_assembly.call(value),
                    }
                }
            }
            for (label, value) in [
                ("Shaded", RenderMode::Shaded),
                ("Wireframe", RenderMode::Wireframe),
                ("Hybrid", RenderMode::Hybrid),
            ] {
                DockMenuItem {
                    key: "{label}",
                    label: label.to_owned(),
                    checked: Some(mode == value),
                    onclick: move |_| on_mode.call(value),
                }
            }
            DockMenuItem {
                label: "Hidden".to_owned(), icon: Some(DockIcon::EyeOff),
                checked: Some(show_hidden),
                keep_open: true,
                onclick: move |_| transient.with_mut(|state| state.show_hidden = !state.show_hidden),
            }
        }
    }
}

/// Dedicated leaf component for the Case dock's Build menu. Takes the
/// workspace-computed [`CaseActions`] value (plain data, so no new
/// subscriptions) and surfaces generate/update/cancel plus export scopes.
#[component]
fn CaseBuildMenu(actions: CaseActions) -> Element {
    let collision_checks = crate::case_collision::use_case_collision_controls();
    rsx! {
        DockPopover { id: "build", label: "Build", icon: DockIcon::Play,
            div { class: "flex flex-wrap items-center gap-2",
                CaseBuildControls { actions, shelf: true }
            }
            {collision_checks}
        }
    }
}

/// Dedicated leaf component for the Case dock's Camera menu, offering the
/// reference design's Iso/Top/Bottom/Front/Side [`CameraViewPreset`]s.
#[component]
fn CaseCameraMenu() -> Element {
    use boardstudio_web_ui_shared::viewport_3d::camera::{CameraDragTool, StageCameraDragTool};

    let bridge = try_use_context::<Viewport3dControlBridge>();
    let camera_active = bridge.as_ref().is_some_and(|bridge| bridge.is_active());
    let drag_tool = try_use_context::<StageCameraDragTool>().map(|stage| stage.tool);
    rsx! {
        DockMenu { id: "camera", label: "Camera".to_owned(), icon: DockIcon::Cube,
            if let Some(mut drag_tool) = drag_tool {
                for (label, mode, icon) in [
                    ("Orbit", CameraDragTool::Orbit, DockIcon::Refresh),
                    ("Pan", CameraDragTool::Pan, DockIcon::Pan),
                ] {
                    DockMenuItem {
                        key: "{label}",
                        label: label.to_owned(),
                        icon: Some(icon),
                        checked: Some(drag_tool() == mode),
                        disabled: !camera_active,
                        onclick: move |_| drag_tool.set(mode),
                    }
                }
            }
            for (preset, short, icon) in [
                (CameraViewPreset::Isometric, "Iso", DockIcon::Cube),
                (CameraViewPreset::Top, "Top", DockIcon::AlignTop),
                (CameraViewPreset::Bottom, "Bottom", DockIcon::AlignBottom),
                (CameraViewPreset::Front, "Front", DockIcon::AlignMiddle),
                (CameraViewPreset::Side, "Side", DockIcon::AlignRight),
            ] {
                {
                    let bridge = bridge.clone();
                    rsx! {
                        DockMenuItem {
                            key: "{short}",
                            label: short.to_owned(),
                            icon: Some(icon),
                            disabled: !camera_active,
                            onclick: move |_| {
                                if let Some(bridge) = &bridge {
                                    let _ = bridge.view(preset);
                                }
                            },
                        }
                    }
                }
            }
        }
    }
}

/// Dedicated leaf component for the Case dock's edit-mode toggles, keeping
/// the `CaseWorkspaceState` edit-mode subscription out of `CaseWorkspace`.
#[component]
fn CaseEditButtons(edit_groups: Vec<usize>) -> Element {
    let bridge = try_use_context::<Viewport3dControlBridge>();
    let edit_mode =
        try_use_context::<crate::workspace::CaseWorkspaceState>().map(|s| s.edit_mode());
    let Some(mut edit_mode) = edit_mode else {
        return rsx! {};
    };
    rsx! {
        for group in edit_groups {
            if let Some(label) = match group {
                0 => Some("Edit gaskets"),
                1 => Some("Edit mounts"),
                2 => Some("Edit battery"),
                _ => None,
            } {
                {
                    let active = edit_mode() == Some(group);
                    let bridge = bridge.clone();
                    rsx! {
                        DockButton {
                            key: "{group}",
                            label: label.to_owned(),
                            icon: DockIcon::Target,
                            pressed: Some(active),
                            onclick: move |_| {
                                let next = (edit_mode() != Some(group)).then_some(group);
                                edit_mode.set(next);
                                if next.is_some()
                                    && let Some(bridge) = &bridge
                                {
                                    let _ = bridge.view(CameraViewPreset::Top);
                                }
                            },
                        }
                    }
                }
            }
        }
    }
}

/// Floating edge-docked Case toolbar: Display (assembly + render mode) >
/// Build (generate/update/cancel + exports) > Camera (presets) >, plus
/// edit-mode toggles. Mirrors the reference `TOOLBARS.case` lanes and
/// replaces the old top trigger-row + shelf toolbar.
pub(crate) fn use_case_tool_dock(
    visible: bool,
    actions: Option<&CaseActions>,
    edit_groups: &[usize],
) -> Option<Element> {
    let actions = actions?;
    if !visible {
        return None;
    }
    let has_generated_bodies = actions
        .current_scene
        .as_ref()
        .is_some_and(|scene| scene.result.bodies.iter().any(|body| body.id != "pcb"));
    let build = actions.clone();
    let edits: Vec<usize> = edit_groups.to_vec();
    Some(rsx! {
        ToolDock { aria_label: "Case tools",
            CaseDisplayMenu { has_generated_bodies }
            DockDivider {}
            CaseBuildMenu { actions: build }
            DockDivider {}
            CaseCameraMenu {}
            if !edits.is_empty() {
                DockDivider {}
                CaseEditButtons { edit_groups: edits }
            }
        }
    })
}

fn toolbar_action_btn(label: &'static str, disabled: bool, on_click: Callback<()>) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "layout-toolbar-control",
            disabled,
            onclick: move |_| on_click.call(()),
            "{label}"
        }
    }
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
    let label_class = format!(
        "{}flex flex-none items-center gap-1.5 text-xs whitespace-nowrap text-muted-foreground [@media(pointer:coarse)]:min-h-11",
        if shelf { "" } else { "mx-1.5 " }
    );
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
        {toggle}
        {toolbar_action_btn(
            "Update preview",
            !actions.generation_ready || actions.generation_busy,
            on_generate,
        )}
        if !shelf || actions.generation_busy {
            {toolbar_action_btn("Cancel", !actions.generation_busy, on_cancel)}
        } else {
            {toolbar_action_btn(
                if actions.has_reusable_result { "Regenerate" } else { "Generate" },
                !actions.generation_ready,
                on_generate,
            )}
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
