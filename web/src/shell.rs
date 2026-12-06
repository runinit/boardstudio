//! BoardStudio page shell for bootstrapping, theme, and task navigation.
mod actions;
mod header;
pub(crate) mod notifications;
pub(crate) mod router;
mod runtime;
mod shortcuts;

use boardstudio_application::Durability;
use boardstudio_model::model::ProjectDoc;
use boardstudio_web_layout::canvas_interaction::{CanvasEvent, CanvasMode, LayoutInteraction};
use boardstudio_web_layout::workspace::use_layout_input;
use boardstudio_web_runtime::runtime::Runtime;
use boardstudio_web_ui_model::{Workspace, state::CompactPanelState};
use boardstudio_web_ui_shared::{dom, panels};
use boardstudio_web_workspaces::library::{
    Library, LibrarySavedProjects, LibrarySidePanel, use_project_tools,
};
use boardstudio_web_workspaces::setup::use_keyboard_creation;
use dioxus::prelude::*;
use std::{cell::Cell, rc::Rc, sync::Arc};

#[allow(non_snake_case)]
pub fn App() -> Element {
    rsx! { notifications::NotificationProvider { WorkbenchApp {} } }
}

#[component]
fn WorkbenchApp() -> Element {
    let runtime = use_hook(Runtime::new);
    let runtime = match runtime {
        Ok(runtime) => runtime,
        Err(error) => return rsx! { main { role: "alert", "Browser startup failed: {error}" } },
    };
    let (preference_warning, layers) = runtime::use_workbench_appearance();
    let runtime::RuntimeBundle {
        store,
        project_created,
        pending_new_keyboard,
        new_keyboard_error,
        workspace,
        project_browser,
        return_workspace,
    } = runtime::use_workbench_runtime(runtime.clone(), layers);
    use_keyboard_creation(
        store,
        pending_new_keyboard,
        project_created,
        new_keyboard_error,
    );
    use_project_tools();
    let panel_width = panels::use_panel_settings(panels::PanelSide::Inspector, preference_warning);
    let sheet_height = use_signal(|| None);
    use_context_provider(|| panels::RightPanelDimensions {
        desktop: panel_width,
        sheet_height,
    });
    use_context_provider(|| panels::RightPanelChrome {
        header: header::panel_header,
        tabs: rsx! { header::WorkspaceTabs {} },
        footer: rsx! { header::PanelFooter {} },
    });
    let layout_input = use_layout_input();
    let current_view = (workspace(), project_browser());
    let previous_view = use_hook(|| Rc::new(Cell::new(current_view)));
    let previous_panel_view = use_hook(|| Rc::new(Cell::new(current_view)));
    let interaction = use_context::<LayoutInteraction>();
    let requested_workspace_panel = use_context::<panels::RequestedWorkspacePanel>().0;
    let panel_tab_memory = use_hook(|| CopyValue::new(panels::PanelTabMemory::default()));
    let mut ret_ws = return_workspace;
    // Synchronous panel transition: record the previous tab and apply the
    // remembered/default tab in the same commit as the workspace change, so
    // the first paint already shows the right tab (no post-render flash).
    // Loop-free: the guard below runs once per workspace change, and the panel
    // writes mark only panel subscribers (never this component) dirty.
    {
        let previous = previous_panel_view.replace(current_view);
        if previous.0 != current_view.0 {
            panels::apply_workspace_panel_defaults(
                previous.0,
                current_view.0,
                requested_workspace_panel,
                panel_tab_memory,
                store.panels,
            );
        }
    }
    use_effect(use_reactive((&current_view,), {
        let runtime = runtime.clone();
        move |(current,)| {
            let previous = previous_view.replace(current);
            let active = current.0;
            if previous.0 == Workspace::Pcb
                && active != Workspace::Pcb
                && let Some(scope) = runtime.scope()
            {
                interaction.cancel_scoped(&scope);
            }
            if active != Workspace::Export && *ret_ws.peek() != active {
                ret_ws.set(active);
            }
            // Catalogue and PCB placement can hand an already armed tool into Layout.
            if previous != current
                && !(current == (Workspace::Layout, false)
                    && matches!(
                        interaction.current(),
                        Some(
                            CanvasMode::PlacingPart
                                | CanvasMode::PlacingMatrix
                                | CanvasMode::PlacingMirroredPair
                        )
                    ))
            {
                layout_input.dispatch(CanvasEvent::WorkspaceChanged);
            }
        }
    }));
    let has_project = store.document.read().is_some();
    rsx! {
        link { rel: "stylesheet", href: "assets/workbench-base.css" }
        link { rel: "stylesheet", href: "assets/firmware-keymap-panel.css" }
        link { rel: "stylesheet", href: "assets/tailwind.css" }
        main { id: "m1-workbench", tabindex: "-1", class: "flex h-dvh min-h-0 w-full flex-col overflow-hidden focus:outline-none",
            onkeyup: move |event| layout_input.keyup(event),
            onfocusout: move |event| layout_input.focusout(event),
            onpointerdown: move |event| layout_input.pointerdown(event),
            onpointermove: move |event| layout_input.pointermove(event),
            onpointerup: move |event| layout_input.pointerup(event),
            onmounted: move |event| async move {
                if dom::document_active_element().is_some_and(|element| dom::tag_name(&element) == "BODY")
                {
                    let _ = event.set_focus(true).await;
                }
            },
            onkeydown: {
                let runtime = runtime.clone();
                move |event: KeyboardEvent| {
                    let in_workbench = !project_browser();
                    let current_workspace = workspace();
                    let layout = in_workbench && current_workspace == Workspace::Layout;
                    let canvas = in_workbench
                        && matches!(
                            current_workspace,
                            Workspace::Layout | Workspace::Pcb | Workspace::Keymap | Workspace::Keycaps
                        );
                    layout_input.keydown(&event, layout, canvas);
                    shortcuts::handle_history_shortcut(runtime.clone(), event);
                }
            },
            if has_project {
                div { class: "workbench-editor", hidden: project_browser(), inert: project_browser().then_some(""),
                    if workspace() == Workspace::Export { header::ExportNavigation {} }
                    router::Editor {}
                }
            }
            LibraryLanding { visible: project_browser() || !has_project, has_project }
            notifications::RuntimeNotifications {}
            if preference_warning() {
                p { role: "status", "aria-live": "polite", class: "m-0 flex-none truncate border-t border-border bg-card px-3 py-[5px] text-xs text-muted-foreground",
                    "Preferences are session-only because browser storage is unavailable."
                }
            }
            if !new_keyboard_error().is_empty() {
                p { role: "alert", class: "m-0 flex-none truncate border-t border-border bg-card px-3 py-[5px] text-xs text-muted-foreground", "{new_keyboard_error()}" }
            }
        }
    }
}

#[component]
fn LibrarySurface(has_project: bool) -> Element {
    rsx! {
        div { class: "library-surface",
            div { class: "library-inner",
                header::LibraryNavigation { has_project }
                Library { project_menu: false }
            }
        }
    }
}

#[component]
fn LibraryLanding(visible: bool, has_project: bool) -> Element {
    header::use_guide_request_relay();
    let saved = use_signal(Vec::<Arc<ProjectDoc>>::new);
    let library_panel_active = use_signal(|| Some(panels::PanelSide::Inspector));
    use_context_provider(|| LibrarySavedProjects(saved));
    use_context_provider(|| CompactPanelState {
        active: library_panel_active,
    });
    use_context_provider(|| panels::RightPanelChrome {
        header: header::library_panel_header,
        tabs: rsx! {},
        footer: rsx! {},
    });
    if !visible {
        return rsx! {};
    }
    let inspector = has_project.then(|| {
        rsx! {
            panels::InspectorPanel {
                heading: Some("Library"),
                aria_label: Some("Library panel"),
                LibrarySidePanel {}
            }
        }
    });
    rsx! {
        panels::DockLayout {
            objects: None,
            inspector,
            id_prefix: Some("library"),
            panel_label: Some("Library panel"),
            LibrarySurface { has_project }
        }
    }
}

pub(super) fn durability_state(durability: &Durability) -> &'static str {
    match durability {
        Durability::Saved { .. } => "saved",
        Durability::Saving { .. } => "saving",
        Durability::Failed { .. } => "failed",
        _ => "pending",
    }
}
