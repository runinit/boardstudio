//! Reusable direct-rendered workspace chrome for every owning workspace.
//!
//! Each owning workspace renders `<WorkspaceChrome ... />` directly under its own
//! providers with named child elements (`objects`, `inspector`, `toolbar`,
//! `canvas`, `layers`, `status`, plus optional header/overlay slots).
use crate::findings_inspector::{FindingNavigator, LayoutFindingsInspector};
use crate::layer_dock::LayerDockOutlet;
use crate::panels::{DockLayout, InspectorPanel, ObjectsPanel, WorkspacePanelSettings};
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
    hidden: bool,
    inert: Option<&'static str>,
}

fn stage_toolbar_visible(workspace: Workspace, guide_active: bool) -> bool {
    workspace != Workspace::Export && !guide_active
}

fn toolbar_shelf_attrs(open: bool) -> ToolbarShelfAttrs {
    ToolbarShelfAttrs {
        class: if open {
            "toolbar-shelf is-open"
        } else {
            "toolbar-shelf"
        },
        hidden: !open,
        inert: (!open).then_some(""),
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
) -> Element {
    let store = use_app_store();
    let panel_settings = use_context::<WorkspacePanelSettings>();
    let navigator = try_use_context::<FindingNavigator>();
    let runtime = store.runtime();
    let is_export = workspace == Workspace::Export;
    let viewport_3d_bridge = crate::viewport_3d::use_viewport_3d_bridge();
    use_context_provider(|| viewport_3d_bridge);

    let objects_panel = if !is_export {
        Some(rsx! {
            ObjectsPanel {
                compact_open: store.panels.objects_open,
                settings: panel_settings.objects,
                header_action: objects_header_action,
                div { class: "min-h-0 min-w-0 flex-[1_1_auto] overflow-x-hidden overflow-y-auto",
                    {objects}
                }
                div { class: "relative mt-auto min-w-0 flex-none border-t border-border max-[760px]:[&_button]:min-h-control-touch [&>[data-slot=collapsible]]:overflow-visible [&_[id=m1-layers-list]]:absolute [&_[id=m1-layers-list]]:bottom-full [&_[id=m1-layers-list]]:left-0 [&_[id=m1-layers-list]]:z-30 [&_[id=m1-layers-list]]:w-full [&_[id=m1-layers-list]]:max-h-[min(65vh,520px)] [&_[id=m1-layers-list]]:overflow-auto [&_[id=m1-layers-list]]:rounded-t-xl [&_[id=m1-layers-list]]:border [&_[id=m1-layers-list]]:border-border-strong [&_[id=m1-layers-list]]:bg-card [&_[id=m1-layers-list]]:p-3",
                    {layers}
                    LayerDockOutlet {}
                }
                {objects_footer}
            }
        })
    } else {
        None
    };

    let inspector_panel = if !is_export {
        let findings_override = navigator.as_ref().and_then(|nav| {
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
        });
        Some(rsx! {
            InspectorPanel {
                compact_open: store.panels.inspector_open,
                settings: panel_settings.inspector,
                if let Some(findings_view) = findings_override {
                    {findings_view}
                } else {
                    {inspector}
                }
            }
        })
    } else {
        None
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
                            title: "Undo",
                            onkeydown: crate::keyboard::stop_space_pan,
                            onclick: move |_| { let _ = undo_rt.undo(); },
                            "Undo"
                        }
                        button {
                            r#type: "button",
                            class: "toolbar-history-btn",
                            aria_label: "Redo",
                            title: "Redo",
                            onkeydown: crate::keyboard::stop_space_pan,
                            onclick: move |_| { let _ = redo_rt.redo(); },
                            "Redo"
                        }
                    }
                    if let Some(shelf) = toolbar_shelf {
                        div {
                            class: shelf_attrs.class,
                            hidden: shelf_attrs.hidden,
                            inert: shelf_attrs.inert,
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
                DockLayout { objects: objects_panel, inspector: inspector_panel, guide: guide.panel, {stage} }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{stage_toolbar_visible, toolbar_shelf_attrs};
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
    fn closed_toolbar_shelf_is_hidden_and_inert() {
        let closed = toolbar_shelf_attrs(false);
        assert_eq!(closed.class, "toolbar-shelf");
        assert!(closed.hidden);
        assert_eq!(closed.inert, Some(""));

        let open = toolbar_shelf_attrs(true);
        assert_eq!(open.class, "toolbar-shelf is-open");
        assert!(!open.hidden);
        assert_eq!(open.inert, None);
    }
}
