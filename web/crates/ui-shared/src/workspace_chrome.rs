//! Reusable direct-rendered workspace chrome replacing `WorkspaceOutlet` & `use_publish_surfaces`.
//!
//! Each owning workspace renders `<WorkspaceChrome ... />` directly under its own
//! providers with named child elements (`objects`, `inspector`, `toolbar`,
//! `canvas`, `layers`, `status`, plus optional header/overlay slots).
use crate::findings_inspector::{FindingNavigator, LayoutFindingsInspector};
use crate::layer_dock::LayerDockOutlet;
use crate::panels::{DockLayout, InspectorPanel, ObjectsPanel, WorkspacePanelSettings};
use crate::ui::toolbar::{Toolbar, ToolbarButton};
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
}

fn canvas_focus_handler(
    mut objects_open: Signal<bool>,
    mut inspect_open: Signal<bool>,
    workspace: Signal<Workspace>,
) -> impl FnMut(FocusEvent) + Clone + 'static {
    move |_| {
        let compact = web_sys::window()
            .and_then(|window| window.match_media("(max-width: 760px)").ok().flatten())
            .is_some_and(|query| query.matches());
        if workspace() == Workspace::Case && compact {
            if objects_open() {
                objects_open.set(false);
            }
            if inspect_open() {
                inspect_open.set(false);
            }
        }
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
    canvas: Element,
    #[props(default)] canvas_overlay: Option<Element>,
    #[props(default)] status: Option<Element>,
    #[props(default)] guide: ChromeGuideSlots,
) -> Element {
    let store = use_app_store();
    let panel_settings = use_context::<WorkspacePanelSettings>();
    let navigator = try_use_context::<FindingNavigator>();
    let runtime = store.runtime();
    let guide_none = !guide.active;
    let is_export = workspace == Workspace::Export;
    let has_inspector = !is_export;

    let objects_panel = if guide_none {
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

    let inspector_panel = if has_inspector && guide_none {
        let findings_override = navigator.as_ref().and_then(|nav| {
            if !nav.findings_open() {
                return None;
            }
            let scope = store.scope.read().clone()?;
            let snapshot = store.accepted_snapshot()?;
            let document = store
                .resolved_document
                .read()
                .as_ref()
                .map(|doc| doc.0.clone())
                .unwrap_or_else(|| snapshot.document.clone());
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

    let desk_class = if is_export {
        "dock-desk relative flex min-h-0 flex-1 flex-row gap-2 overflow-hidden bg-background p-2 [&_[id=workspace-panel-sheet]]:hidden!"
    } else {
        "dock-desk relative flex min-h-0 flex-1 flex-row gap-2 overflow-hidden bg-background p-2"
    };
    let panel_class = if guide.active {
        "relative order-2 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-xl border-0 bg-card shadow-sm [container:layout-canvas/inline-size] [&>[data-workspace-toolbar]]:hidden"
    } else if is_export {
        "relative order-2 flex min-h-0 min-w-0 flex-1 flex-col overflow-auto rounded-xl border-0 bg-card shadow-sm"
    } else {
        "relative order-2 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-xl border-0 bg-card shadow-sm [container:layout-canvas/inline-size]"
    };

    let undo_rt = runtime.clone();
    let redo_rt = runtime;
    rsx! {
        section { class: "flex min-h-0 flex-1 flex-col", "aria-label": "Keyboard editor",
            div { class: desk_class,
                DockLayout {
                    objects: objects_panel,
                    inspector: inspector_panel,
                }
                {guide.panel}
                section {
                    class: panel_class,
                    role: "region",
                    id: "m1-workspace-panel",
                    aria_label: "{workspace} workspace",
                    onfocusin: canvas_focus_handler(store.panels.objects_open, store.panels.inspector_open, store.workspace),
                    {canvas_overlay}
                    if !is_export {
                        {toolbar}
                    }
                    if let Some(preview) = guide.project_preview {
                        {preview}
                    } else {
                        {canvas}
                    }
                }
            }
            footer { class: "shell-footer", hidden: is_export, aria_label: "Canvas status",
                Toolbar { class: "shell-history", aria_label: "Footer edit history",
                    ToolbarButton { index: 0usize, aria_label: "Undo", on_click: move |_| { let _ = undo_rt.undo(); }, "Undo" }
                    ToolbarButton { index: 1usize, aria_label: "Redo", on_click: move |_| { let _ = redo_rt.redo(); }, "Redo" }
                }
                if let Some(status) = status {
                    {status}
                } else {
                    span { "{store.camera.read().zoom * 100.0:.0}%" }
                }
            }
        }
    }
}
