//! Reusable direct-rendered workspace chrome for every owning workspace.
//!
//! Each owning workspace renders `<WorkspaceChrome ... />` directly under its own
//! providers with named child elements (`objects`, `inspector`, `tool_dock`,
//! `canvas`, `layers`, plus optional header/overlay slots).
use crate::findings_inspector::{FindingNavigator, LayoutFindingsInspector};
use crate::layer_dock::{LayerDockOutlet, has_docked_layers};
use crate::panels::{
    DockLayout, InspectorPanel, ObjectsPanel, PanelSide, WorkspacePanelTabs, select_panel,
};
use crate::tool_dock::DockIcon;
use crate::ui::button::{Button, ButtonSize, ButtonVariant};
use boardstudio_model::model::{Scope as FindingScope, Severity};
use boardstudio_web_ui_model::{
    Workspace,
    finding_navigation::{LayoutFindingSource, layout_findings_for_display},
    use_app_store,
};
use dioxus::prelude::*;
use std::rc::Rc;

/// Optional Setup Guide chrome overrides supplied by the page shell directly
/// in the render tree (no `Signal<Element>` publication).
#[derive(Clone, Default, PartialEq)]
pub struct ChromeGuideSlots {
    pub active: bool,
    pub panel: Option<Element>,
    pub project_preview: Option<Element>,
    pub empty_board: Option<Element>,
}

fn tool_dock_visible(workspace: Workspace, guide_active: bool) -> bool {
    workspace != Workspace::Export && !guide_active
}

/// Where the Layout findings review renders. `DockLayout` hides the
/// objects/inspector columns behind `guide.panel` while the Setup Guide owns
/// the panel, so findings opened from `Review` must move into the guide slot
/// to stay visible instead of rendering into the hidden inspector column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FindingsPlacement {
    InspectorDefault,
    InspectorFindings,
    GuideSlotFindings,
}

fn findings_placement(findings_open: bool, guide_showing: bool) -> FindingsPlacement {
    match (findings_open, guide_showing) {
        (true, true) => FindingsPlacement::GuideSlotFindings,
        (true, false) => FindingsPlacement::InspectorFindings,
        (false, _) => FindingsPlacement::InspectorDefault,
    }
}

#[component]
pub fn WorkspaceChrome(
    workspace: Workspace,
    #[props(default)] objects: Option<Element>,
    #[props(default)] objects_header_action: Option<Element>,
    #[props(default)] objects_footer: Option<Element>,
    #[props(default)] layers: Option<Element>,
    #[props(default)] inspector: Option<Element>,
    #[props(default)] tool_dock: Option<Element>,
    canvas: Element,
    #[props(default)] canvas_overlay: Option<Element>,
    #[props(default)] guide: ChromeGuideSlots,
    #[props(default)] panel_tabs: WorkspacePanelTabs,
) -> Element {
    let store = use_app_store();
    let navigator = try_use_context::<FindingNavigator>();
    let is_export = workspace == Workspace::Export;
    let objects_slot_meta = panel_tabs.slot_for(PanelSide::Objects);
    let inspector_slot_meta = panel_tabs.slot_for(PanelSide::Inspector);
    let local_viewport_3d_bridge = crate::viewport_3d::use_viewport_3d_bridge();
    let viewport_3d_bridge = try_use_context::<crate::viewport_3d::Viewport3dControlBridge>()
        .unwrap_or(local_viewport_3d_bridge);
    use_context_provider(|| viewport_3d_bridge);

    let objects_panel = if !is_export {
        Some(rsx! {
            ObjectsPanel {
                header_action: objects_header_action,
                heading: Some(objects_slot_meta.label),
                aria_label: Some(objects_slot_meta.aria_label),
                div { class: "min-h-0 min-w-0 flex-[1_1_auto] overflow-x-hidden overflow-y-auto",
                    {objects}
                }
                if layers.is_some() || has_docked_layers() {
                    div { class: "relative mt-auto min-w-0 flex-none border-t border-border max-[760px]:[&_button]:min-h-control-touch [&>[data-slot=collapsible]]:overflow-visible [&_[id=m1-layers-list]]:absolute [&_[id=m1-layers-list]]:bottom-full [&_[id=m1-layers-list]]:left-0 [&_[id=m1-layers-list]]:z-30 [&_[id=m1-layers-list]]:w-full [&_[id=m1-layers-list]]:max-h-[min(65vh,520px)] [&_[id=m1-layers-list]]:overflow-auto [&_[id=m1-layers-list]]:rounded-t-xl [&_[id=m1-layers-list]]:border [&_[id=m1-layers-list]]:border-border-strong [&_[id=m1-layers-list]]:bg-card [&_[id=m1-layers-list]]:p-3",
                        {layers}
                        LayerDockOutlet {}
                    }
                }
                {objects_footer}
            }
        })
    } else {
        None
    };

    let findings_view: Option<Element> = if is_export {
        None
    } else {
        navigator.as_ref().and_then(|nav| {
            if !(nav.findings_open)() {
                return None;
            }
            let scope = store.scope.read().clone()?;
            let snapshot = store.accepted_snapshot()?;
            let document = store.resolved_document_or(&snapshot);
            let preview = store.display_preview.read().clone();
            let findings = layout_findings_for_display(
                &snapshot.scene.findings,
                preview.as_ref().map(|p| p.findings.as_slice()),
            );
            let close_nav = nav.clone();
            let navigate_nav = nav.clone();
            Some(rsx! {
                LayoutFindingsInspector {
                    open: true,
                    document: Rc::new((*document).clone()),
                    findings,
                    source: LayoutFindingSource {
                        workspace,
                        generation: scope.scope_epoch,
                        scope,
                        token: snapshot.token,
                        revision: snapshot.document.revision,
                    },
                    on_close: move |()| close_nav.close_layout_findings(),
                    on_navigate: move |request| navigate_nav.request_layout_finding(request),
                }
            })
        })
    };
    let placement = findings_placement(
        findings_view.is_some(),
        guide.active && guide.panel.is_some(),
    );
    let (inspector_content, guide_findings) = match placement {
        FindingsPlacement::InspectorFindings => (findings_view.or(inspector), None),
        FindingsPlacement::GuideSlotFindings => (inspector, findings_view),
        FindingsPlacement::InspectorDefault => (inspector, None),
    };

    let inspector_panel = if !is_export {
        Some(rsx! {
            InspectorPanel {
                heading: Some(inspector_slot_meta.label),
                aria_label: Some(inspector_slot_meta.aria_label),
                {inspector_content}
            }
        })
    } else {
        None
    };
    // While the guide owns the panel, findings review renders above the guide.
    // Keep one stable wrapper tree so toggling findings never remounts the guide
    // (preserving its local disclosure state and avoiding re-running onmounted focus).
    let guide_slot = match (guide.panel, guide_findings) {
        (Some(panel), findings) => {
            let guide_hidden = findings.is_some();
            Some(rsx! {
                div { class: "flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto",
                    div {
                        class: if guide_hidden { "hidden" } else { "flex min-h-0 min-w-0 flex-1 flex-col" },
                        hidden: guide_hidden,
                        inert: guide_hidden.then_some(""),
                        "aria-hidden": guide_hidden.then_some("true"),
                        {panel}
                    }
                    if let Some(findings) = findings {
                        {findings}
                    }
                }
            })
        }
        (None, Some(findings)) => Some(findings),
        (None, None) => None,
    };

    let stage_class = if is_export {
        "workspace-stage workspace-export-stage"
    } else {
        "workspace-stage"
    };
    let project_preview = if is_export {
        None
    } else {
        guide.project_preview
    };
    let panel_open = (store.panels.active)().is_some();
    let workspace_slug = workspace.as_str().to_ascii_lowercase();
    let show_tool_dock = tool_dock_visible(workspace, guide.active);
    let stage = rsx! {
        section {
            class: stage_class,
            role: "region",
            id: "m1-workspace-panel",
            "data-workspace": workspace_slug,
            "data-panel-open": panel_open,
            aria_label: "{workspace} workspace",
            if is_export {
                {canvas_overlay}
                {canvas}
                {guide.empty_board}
            } else {
                div { class: "stage-body",
                    {canvas_overlay}
                    if let Some(preview) = project_preview {
                        {preview}
                    } else {
                        {canvas}
                        {guide.empty_board}
                        if show_tool_dock {
                            {tool_dock}
                        }
                    }
                }
            }
        }
    };
    let mut warnings_open = use_signal(|| false);
    let warnings_drawer = if is_export {
        None
    } else {
        let findings = store
            .accepted_snapshot()
            .map(|snapshot| {
                let preview = store.display_preview.read().clone();
                layout_findings_for_display(
                    &snapshot.scene.findings,
                    preview.as_ref().map(|p| p.findings.as_slice()),
                )
            })
            .unwrap_or_default();
        let error_count = findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .count();
        let warning_count = findings
            .iter()
            .filter(|f| f.severity == Severity::Warning)
            .count();
        let expanded = warnings_open();
        let title = if warning_count == 1 {
            "1 warning".to_owned()
        } else {
            format!("{warning_count} warnings")
        };
        let err_label = if error_count == 1 {
            "1 error".to_owned()
        } else {
            format!("{error_count} errors")
        };
        let nav_for_review = navigator.clone();
        let dot_class = match (error_count, warning_count) {
            (0, 0) => "status-dot ok",
            (0, _) => "status-dot",
            _ => "status-dot error",
        };
        Some(rsx! {
            section { class: "warnings-drawer", id: "warningsDrawer", aria_label: "Warnings",
                button {
                    r#type: "button",
                    class: "warnings-head",
                    id: "warningsBtn",
                    aria_expanded: "{expanded}",
                    aria_controls: "warningsBody",
                    onclick: move |_| warnings_open.toggle(),
                    i { class: "{dot_class}", "aria-hidden": "true" }
                    span { "{title}" }
                    span { class: "warnings-count", "{err_label}" }
                    span { class: "warnings-chevron", "aria-hidden": "true",
                        {DockIcon::ChevronRight.render()}
                    }
                }
                div {
                    class: "warnings-body",
                    id: "warningsBody",
                    hidden: !expanded,
                    if findings.is_empty() {
                        p { class: "text-xs text-muted-foreground m-0", "No active findings." }
                    } else {
                        ul { class: "warnings-list",
                            for finding in findings.iter().take(4) {
                                {
                                    let (icon, severity_class) = match finding.severity {
                                        Severity::Error => (DockIcon::Warning, "is-error"),
                                        Severity::Warning => (DockIcon::Warning, ""),
                                        Severity::Info => (DockIcon::Info, "is-info"),
                                    };
                                    let scope = match finding.scope {
                                        FindingScope::Layout => "Layout",
                                        FindingScope::Outline => "Board outline",
                                        FindingScope::Pcb => "PCB",
                                        FindingScope::Case => "Case",
                                    };
                                    rsx! {
                                        li { key: "{finding.id}", class: "od-finding-row {severity_class}",
                                            {icon.render()}
                                            div {
                                                strong { "{finding.message}" }
                                                p { "{scope}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(mut nav) = nav_for_review {
                            Button {
                                variant: ButtonVariant::Outline,
                                size: ButtonSize::Sm,
                                class: "warnings-review",
                                onclick: move |_| {
                                    nav.findings_open.set(true);
                                    select_panel(nav.panels, Some(PanelSide::Inspector));
                                },
                                "Review findings"
                            }
                        }
                    }
                }
            }
        })
    };
    rsx! {
        section { class: "flex min-h-0 flex-1 flex-col", "aria-label": "Keyboard editor",
            if is_export {
                {stage}
            } else {
                DockLayout {
                    objects: objects_panel,
                    inspector: inspector_panel,
                    guide: guide_slot,
                    warnings: warnings_drawer,
                    panel_tabs,
                    {stage}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FindingsPlacement, findings_placement, tool_dock_visible};
    use boardstudio_web_ui_model::Workspace;

    #[test]
    fn tool_dock_hides_on_export_and_active_guide() {
        assert!(!tool_dock_visible(Workspace::Export, false));
        assert!(!tool_dock_visible(Workspace::Export, true));
        assert!(!tool_dock_visible(Workspace::Layout, true));
        assert!(!tool_dock_visible(Workspace::Case, true));

        for workspace in [
            Workspace::Layout,
            Workspace::Pcb,
            Workspace::Keymap,
            Workspace::Keycaps,
            Workspace::Case,
            Workspace::Parts,
        ] {
            assert!(tool_dock_visible(workspace, false));
        }
    }

    #[test]
    fn findings_review_surfaces_in_guide_slot_while_guide_owns_panel() {
        assert_eq!(
            findings_placement(false, false),
            FindingsPlacement::InspectorDefault
        );
        assert_eq!(
            findings_placement(false, true),
            FindingsPlacement::InspectorDefault
        );
        assert_eq!(
            findings_placement(true, false),
            FindingsPlacement::InspectorFindings
        );
        assert_eq!(
            findings_placement(true, true),
            FindingsPlacement::GuideSlotFindings
        );
    }
}
