//! Reusable direct-rendered workspace chrome for every owning workspace.
//!
//! Each owning workspace renders `<WorkspaceChrome ... />` directly under its own
//! providers with named child elements (`objects`, `inspector`, `toolbar`,
//! `canvas`, `layers`, `status`, plus optional header/overlay slots).
use crate::findings_inspector::{FindingNavigator, LayoutFindingsInspector};
use crate::layer_dock::{LayerDockOutlet, has_docked_layers};
use crate::panels::{
    DockLayout, InspectorPanel, ObjectsPanel, PanelSide, WorkspacePanelSettings, WorkspacePanelTabs,
};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ToolbarShelfAttrs {
    class: &'static str,
    inert: Option<&'static str>,
    aria_hidden: Option<&'static str>,
}

fn stage_toolbar_visible(workspace: Workspace, guide_active: bool) -> bool {
    workspace != Workspace::Export && !guide_active
}

/// Closed shelves stay mounted (never `hidden`) so the `150ms` ease-in
/// `grid-template-rows: 1fr -> 0fr` collapse in `docks.css` can animate;
/// `inert` + `aria-hidden` keep the collapsed content strictly out of the
/// keyboard path and the assistive tree while it is closed.
fn toolbar_shelf_attrs(open: bool) -> ToolbarShelfAttrs {
    ToolbarShelfAttrs {
        class: if open {
            "toolbar-shelf is-open"
        } else {
            "toolbar-shelf"
        },
        inert: (!open).then_some(""),
        aria_hidden: (!open).then_some("true"),
    }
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
    #[props(default)] toolbar: Option<Element>,
    #[props(default)] toolbar_shelf: Option<Element>,
    #[props(default)] toolbar_shelf_open: bool,
    canvas: Element,
    #[props(default)] canvas_overlay: Option<Element>,
    #[props(default)] status: Option<Element>,
    #[props(default)] guide: ChromeGuideSlots,
    #[props(default)] panel_tabs: WorkspacePanelTabs,
) -> Element {
    let store = use_app_store();
    let panel_settings = use_context::<WorkspacePanelSettings>();
    let navigator = try_use_context::<FindingNavigator>();
    let runtime = store.runtime();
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
                compact_open: store.panels.objects_open,
                settings: panel_settings.objects,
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
                compact_open: store.panels.inspector_open,
                settings: panel_settings.inspector,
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
    let panel_open = (store.panels.objects_open)() || (store.panels.inspector_open)();
    let workspace_slug = workspace.as_str().to_ascii_lowercase();
    let show_stage_toolbar = stage_toolbar_visible(workspace, guide.active);
    let has_shelf = toolbar_shelf.is_some();
    let shelf_attrs = toolbar_shelf_attrs(toolbar_shelf_open);
    let undo_rt = runtime.clone();
    let redo_rt = runtime;
    let stage = rsx! {
        section {
            class: stage_class,
            role: "region",
            id: "m1-workspace-panel",
            "data-workspace": workspace_slug,
            "data-panel-open": panel_open,
            aria_label: "{workspace} workspace",
            if show_stage_toolbar {
                header {
                    class: "stage-toolbar",
                    role: "region",
                    aria_label: "{workspace} tools",
                    "data-has-shelf": has_shelf,
                    "data-shelf-open": has_shelf.then_some(toolbar_shelf_open),
                    div { class: "toolbar-lanes",
                        {toolbar}
                    }
                    div {
                        class: "toolbar-history",
                        role: "group",
                        aria_label: "Edit history",
                        button {
                            r#type: "button",
                            class: "toolbar-history-btn",
                            aria_label: "Undo",
                            title: "Undo (Ctrl/Cmd+Z)",
                            onkeydown: crate::keyboard::stop_space_pan,
                            onclick: move |_| { let _ = undo_rt.undo(); },
                            svg {
                                class: "size-[15px] fill-none stroke-current",
                                "aria-hidden": "true",
                                view_box: "0 0 24 24",
                                stroke_width: "1.8",
                                stroke_linecap: "round",
                                stroke_linejoin: "round",
                                path { d: "M9 14 4 9l5-5" }
                                path { d: "M4 9h11a5 5 0 0 1 0 10h-3" }
                            }
                        }
                        button {
                            r#type: "button",
                            class: "toolbar-history-btn",
                            aria_label: "Redo",
                            title: "Redo (Ctrl/Cmd+Shift+Z)",
                            onkeydown: crate::keyboard::stop_space_pan,
                            onclick: move |_| { let _ = redo_rt.redo(); },
                            svg {
                                class: "size-[15px] fill-none stroke-current",
                                "aria-hidden": "true",
                                view_box: "0 0 24 24",
                                stroke_width: "1.8",
                                stroke_linecap: "round",
                                stroke_linejoin: "round",
                                path { d: "m15 14 5-5-5-5" }
                                path { d: "M20 9H9a5 5 0 0 0 0 10h3" }
                            }
                        }
                    }
                    if let Some(shelf) = toolbar_shelf {
                        div {
                            class: shelf_attrs.class,
                            inert: shelf_attrs.inert,
                            "aria-hidden": shelf_attrs.aria_hidden,
                            {shelf}
                        }
                    }
                }
            }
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
                        {status}
                    }
                }
            }
        }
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
                    panel_tabs,
                    {stage}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FindingsPlacement, findings_placement, stage_toolbar_visible, toolbar_shelf_attrs,
    };
    use boardstudio_web_ui_model::Workspace;

    #[test]
    fn stage_toolbar_hides_on_export_and_active_guide() {
        assert!(!stage_toolbar_visible(Workspace::Export, false));
        assert!(!stage_toolbar_visible(Workspace::Export, true));
        assert!(!stage_toolbar_visible(Workspace::Layout, true));
        assert!(!stage_toolbar_visible(Workspace::Case, true));

        for workspace in [
            Workspace::Layout,
            Workspace::Pcb,
            Workspace::Keymap,
            Workspace::Keycaps,
            Workspace::Case,
            Workspace::Parts,
        ] {
            assert!(stage_toolbar_visible(workspace, false));
        }
    }

    #[test]
    fn closed_toolbar_shelf_stays_mounted_but_inert_and_hidden_from_at() {
        let closed = toolbar_shelf_attrs(false);
        assert_eq!(closed.class, "toolbar-shelf");
        assert_eq!(closed.inert, Some(""));
        assert_eq!(closed.aria_hidden, Some("true"));

        let open = toolbar_shelf_attrs(true);
        assert_eq!(open.class, "toolbar-shelf is-open");
        assert_eq!(open.inert, None);
        assert_eq!(open.aria_hidden, None);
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
