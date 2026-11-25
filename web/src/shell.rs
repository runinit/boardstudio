//! Thin BoardStudio page shell: bootstrap, theme, header, palette, and workspace router.
mod actions;
mod command_palette;
mod header;
pub(crate) mod notifications;
pub(crate) mod router;
mod runtime;
mod shortcuts;

use boardstudio_application::Durability;
use boardstudio_web_layout::canvas_interaction::{CanvasEvent, CanvasMode, LayoutInteraction};
use boardstudio_web_layout::workspace::use_layout_input;
use boardstudio_web_runtime::runtime::Runtime;
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_shared::panels;
use boardstudio_web_ui_shared::ui::card::Card;
use boardstudio_web_workspaces::library::{Library, ProjectHeaderMenu};
use boardstudio_web_workspaces::setup::use_keyboard_creation;
use dioxus::prelude::*;
use std::{cell::Cell, rc::Rc};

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
    let runtime::HeaderBundle {
        project_name,
        mut settings_open,
        palette,
        on_undo,
        on_redo,
        on_export,
    } = runtime::use_workbench_header(store, workspace, project_browser);
    let layout_input = use_layout_input();
    let current_view = (workspace(), project_browser());
    let previous_view = use_hook(|| Rc::new(Cell::new(current_view)));
    let interaction = use_context::<LayoutInteraction>();
    let requested_workspace_panel = use_context::<panels::RequestedWorkspacePanel>().0;
    let mut ret_ws = return_workspace;
    let mut obj_open = store.panels.objects_open;
    let mut insp_open = store.panels.inspector_open;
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
            if active != Workspace::Export {
                if *ret_ws.peek() != active {
                    ret_ws.set(active);
                }
                if previous.0 != active {
                    panels::apply_workspace_panel_defaults(
                        active,
                        requested_workspace_panel,
                        obj_open,
                        insp_open,
                    );
                }
            } else {
                if *obj_open.peek() {
                    obj_open.set(false);
                }
                if *insp_open.peek() {
                    insp_open.set(false);
                }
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
        link { rel: "stylesheet", href: "assets/header.css" }
        link { rel: "stylesheet", href: "assets/command-palette.css" }
        link { rel: "stylesheet", href: "assets/shell.css" }
        link { rel: "stylesheet", href: "assets/firmware-keymap-panel.css" }
        link { rel: "stylesheet", href: "assets/tailwind.css" }
        main { id: "m1-workbench", tabindex: "-1", class: "flex h-dvh min-h-0 w-full flex-col overflow-hidden focus:outline-none",
            onkeyup: move |event| layout_input.keyup(event),
            onfocusout: move |event| layout_input.focusout(event),
            onpointerdown: move |event| layout_input.pointerdown(event),
            onpointermove: move |event| layout_input.pointermove(event),
            onpointerup: move |event| layout_input.pointerup(event),
            onmounted: move |event| async move {
                if web_sys::window().and_then(|window| window.document())
                    .and_then(|document| document.active_element())
                    .is_some_and(|element| element.tag_name() == "BODY")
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
                    if !shortcuts::handle_palette_shortcut(palette, &event) {
                        shortcuts::handle_history_shortcut(runtime.clone(), event);
                    }
                }
            },
            header::Header {
                project_menu: rsx! { ProjectHeaderMenu { project_name, on_undo, on_redo, on_export,
                    on_settings: move |_| settings_open.set(true),
                } },
                workspace,
                show_workspaces: has_project && !project_browser(),
                has_project,
                on_retry_save: {
                    let runtime = runtime.clone();
                    move |_| runtime.retry_save()
                },
                settings_open,
                palette_open: palette.open,
                on_search: move |_| palette.show(),
                on_undo,
                on_redo,
                on_export,
                panel_controls: rsx! {
                    if has_project && workspace() != Workspace::Export { panels::CompactPanelControls {} }
                },
            }
            command_palette::CommandPalette { state: palette }
            if has_project {
                div { class: "flex min-h-0 flex-1 flex-col", hidden: project_browser(), router::Editor {} }
            }
            if project_browser() || !has_project { LibraryLanding {} }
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
fn LibraryLanding() -> Element {
    rsx! {
        Card { class: "block min-h-0 w-full flex-1 overflow-hidden border-0 bg-canvas p-0 [&>[id=m1-library-landing-content]]:grid [&>[id=m1-library-landing-content]]:h-full [&>[id=m1-library-landing-content]]:min-h-0 [&>[id=m1-library-landing-content]]:w-full [&>[id=m1-library-landing-content]]:max-w-none [&>[id=m1-library-landing-content]]:grid-cols-[minmax(0,2.7fr)_minmax(280px,1fr)] [&>[id=m1-library-landing-content]]:gap-0 max-[1100px]:[&>[id=m1-library-landing-content]]:grid-cols-[minmax(0,1.8fr)_minmax(260px,1fr)] max-[760px]:overflow-auto max-[760px]:[&>[id=m1-library-landing-content]]:flex max-[760px]:[&>[id=m1-library-landing-content]]:h-auto max-[760px]:[&>[id=m1-library-landing-content]]:min-h-full max-[760px]:[&>[id=m1-library-landing-content]]:flex-col",
            Library { project_menu: false }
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
