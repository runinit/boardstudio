//! Workbench panel chrome and navigation for the full-bleed task screens.

use boardstudio_web_ui_model::{Workspace, state::SetupGuideRequest, use_app_store};
use boardstudio_web_ui_shared::{
    project_menu::{ThemePicker, durability_label},
    ui::{
        button::{Button, ButtonVariant},
        icons::ChevronDown,
        popover::{Popover, PopoverContent, PopoverTrigger},
    },
};
use boardstudio_web_workspaces::library::{ProjectBrowserState, ProjectHeaderMenu};
use dioxus::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The menu and Library can remount and restart their local request counters.
pub(super) fn use_guide_request_relay() {
    static NEXT_REQUEST: AtomicUsize = AtomicUsize::new(0);
    let mut guide = use_context::<Signal<Option<SetupGuideRequest>>>();
    let mut request = use_signal(|| None::<SetupGuideRequest>);
    use_context_provider(|| request);
    use_effect(move || {
        if let Some(mut next) = request() {
            let id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
            request.set(None);
            next.request_id = format!("{}-shell-guide-{id}", next.project_id);
            guide.set(Some(next));
        }
    });
}

pub(super) fn panel_header(on_collapse: EventHandler<()>) -> Element {
    rsx! { PanelHeader { on_collapse } }
}

#[component]
fn PanelHeader(on_collapse: EventHandler<()>) -> Element {
    use_guide_request_relay();
    let store = use_app_store();
    let mut settings_open = use_signal(|| false);
    let project_name = store
        .document
        .read()
        .as_ref()
        .map_or_else(|| "Open project".into(), |doc| doc.name.clone());
    let undo = store.runtime();
    let redo = undo.clone();
    rsx! {
        header { class: "workspace-panel-header",
            LibraryButton {}
            div { class: "workspace-project-selector display-font",
                ProjectHeaderMenu {
                    project_name,
                    on_undo: move |_| { let _ = undo.undo(); },
                    on_redo: move |_| { let _ = redo.redo(); },
                    on_export: move |_| store.toggle_export(),
                    on_settings: move |_| settings_open.set(true),
                }
            }
            div { class: "workspace-theme-control", ThemePicker { open: settings_open } }
            Button {
                id: "workspace-panel-collapse", class: "workspace-panel-collapse", variant: ButtonVariant::Ghost,
                aria_label: "Collapse workspace panel", aria_controls: "workspace-panel-sheet", aria_expanded: true,
                onclick: move |_| on_collapse.call(()),
                ChevronDown {}
            }
        }
    }
}

#[component]
pub(super) fn WorkspaceTabs() -> Element {
    let mut workspace = use_app_store().workspace;
    rsx! {
        nav { class: "workspace-panel-tabs", aria_label: "Workspaces",
            for name in Workspace::TABS {
                Button {
                    key: "{name}", id: "m1-workspace-{name}", variant: ButtonVariant::Ghost,
                    aria_label: "Open {name} workspace",
                    aria_current: (workspace() == name).then_some("page".to_string()),
                    onclick: move |_| {
                        workspace.set(name);
                        boardstudio_web_ui_shared::dom::request_frame(move || {
                            if let Some(element) = boardstudio_web_ui_shared::dom::get_element_by_id(
                                &format!("m1-workspace-{name}"),
                            ) {
                                boardstudio_web_ui_shared::dom::focus(&element);
                            }
                        });
                    }, "{name}"
                }
            }
        }
    }
}

#[component]
pub(super) fn PanelFooter() -> Element {
    let store = use_app_store();
    rsx! {
        footer { class: "workspace-panel-footer",
            PanelSaveStatus {}
            Button {
                id: "m1-tab-Export",
                aria_pressed: false,
                onclick: move |_| store.toggle_export(),
                svg {
                    class: "size-[15px] fill-none stroke-current",
                    "aria-hidden": "true",
                    view_box: "0 0 24 24",
                    stroke_width: "1.8",
                    stroke_linecap: "round",
                    stroke_linejoin: "round",
                    path { d: "M12 3v12m0 0 4-4m-4 4-4-4M4 17v3h16v-3" }
                }
                "Export"
            }
        }
    }
}

#[component]
fn PanelSaveStatus() -> Element {
    let store = use_app_store();
    let durability = store.durability.read();
    let save_state = super::durability_state(&durability);
    let label = durability_label(&durability);
    let conflict = matches!(
        &*durability,
        boardstudio_application::Durability::Failed { reason, .. }
            if reason == boardstudio_web_host::host::CONFLICT
    );
    let mut save_open = use_signal(|| false);
    rsx! {
        Popover { is_modal: false, class: "workspace-save", open: save_open(), on_open_change: move |open| save_open.set(open),
            PopoverTrigger { class: "workspace-save-trigger", "data-state": save_state, aria_haspopup: "dialog", aria_expanded: save_open(),
                span { class: "workspace-save-dot", "aria-hidden": "true" }
                span { aria_live: "polite", "{label}" }
            }
            PopoverContent { id: "header-save-details", aria_label: "Local save details",
                div { role: "status",
                    match save_state {
                        "saved" => "Changes are saved in this browser.",
                        "saving" => "Saving changes in this browser…",
                        "failed" if conflict => boardstudio_web_host::host::CONFLICT,
                        "failed" => "Changes could not be saved locally.",
                        _ => "Local save is pending.",
                    }
                }
                if save_state == "failed" && !conflict {
                    Button { variant: ButtonVariant::Secondary, onclick: move |_| store.runtime().retry_save(), "Retry save" }
                }
            }
        }
    }
}

#[component]
fn LibraryButton() -> Element {
    let mut library = use_context::<ProjectBrowserState>().0;
    rsx! {
        Button {
            class: "workspace-library-button", variant: ButtonVariant::Ghost,
            aria_label: "Open project library", title: "Project library",
            onclick: move |_| library.set(true),
            span { class: "inline-flex items-center justify-center", "aria-hidden": "true",
                svg {
                    class: "size-[17px] fill-none stroke-current",
                    "aria-hidden": "true",
                    view_box: "0 0 24 24",
                    stroke_width: "1.8",
                    stroke_linecap: "round",
                    stroke_linejoin: "round",
                    path { d: "M3 5h4v14H3zM9 5h4v14H9zM15 6l4-1 3 13-4 1z" }
                }
            }
        }
    }
}

#[component]
pub(super) fn ExportNavigation() -> Element {
    let store = use_app_store();
    rsx! {
        header { class: "workspace-task-navigation",
            LibraryButton {}
            Button {
                id: "m1-tab-Export", variant: ButtonVariant::Secondary, aria_pressed: true,
                aria_label: "Return to editor", onclick: move |_| store.toggle_export(), "Back to editor"
            }
            WorkspaceTabs {}
        }
    }
}

#[component]
pub(super) fn LibraryPanelChrome() -> Element {
    let store = use_app_store();
    let mut settings_open = use_signal(|| false);
    let project_name = store
        .document
        .read()
        .as_ref()
        .map_or_else(|| "Open project".into(), |doc| doc.name.clone());
    let undo = store.runtime();
    let redo = undo.clone();
    rsx! {
        header { class: "workspace-panel-header",
            LibraryButton {}
            div { class: "workspace-project-selector display-font",
                ProjectHeaderMenu {
                    project_name,
                    on_undo: move |_| { let _ = undo.undo(); },
                    on_redo: move |_| { let _ = redo.redo(); },
                    on_export: move |_| store.toggle_export(),
                    on_settings: move |_| settings_open.set(true),
                }
            }
            div { class: "workspace-theme-control", ThemePicker { open: settings_open } }
        }
    }
}

#[component]
pub(super) fn LibraryNavigation(has_project: bool) -> Element {
    let store = use_app_store();
    let mut library = use_context::<ProjectBrowserState>().0;
    rsx! {
        div { class: "library-topbar",
            if has_project {
                Button {
                    class: "library-crumb",
                    variant: ButtonVariant::Ghost,
                    onclick: move |_| {
                        if *store.workspace.peek() == Workspace::Export {
                            store.toggle_export();
                        }
                        library.set(false);
                    },
                    svg {
                        class: "size-[15px] fill-none stroke-current",
                        "aria-hidden": "true",
                        view_box: "0 0 24 24",
                        stroke_width: "1.7",
                        stroke_linecap: "round",
                        stroke_linejoin: "round",
                        path { d: "M19 12H5M12 19l-7-7 7-7" }
                    }
                    "Back to workbench"
                }
            } else {
                span {}
                div { class: "workspace-theme-control", ThemePicker {} }
            }
        }
    }
}
