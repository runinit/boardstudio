//! Presentation drafts and DOM input are separate from the durable session state.
pub(crate) use boardstudio_web_layout::anchor_badge;
pub(crate) use boardstudio_web_layout::board_inspector;
use boardstudio_web_ui_model::Workspace;
pub(crate) use boardstudio_web_ui_shared::canvas_layers;
pub(crate) use boardstudio_web_ui_shared::canvas_navigation::{
    CanvasNavigationState, use_canvas_navigation_state,
};
mod canvas_status_footer;
pub(crate) use boardstudio_web_case::case_controller;
pub(crate) use boardstudio_web_case::case_display;
mod case_workspace;
mod command_palette;
pub(crate) use boardstudio_web_layout::component_dispatch;
pub(crate) use boardstudio_web_layout::component_inspector;
mod context_summary;
mod editor;
mod empty_board_canvas;
mod export_workspace;
mod header;
pub(crate) use boardstudio_web_layout::inspector;
pub(crate) use boardstudio_web_workspaces::keycaps_finding_marker;
pub(crate) use boardstudio_web_workspaces::keycaps_fit;
pub(crate) use boardstudio_web_workspaces::keycaps_navigation;
pub(crate) use boardstudio_web_workspaces::keycaps_scene;
pub(crate) use boardstudio_web_workspaces::keycaps_settings;
pub(crate) use boardstudio_web_workspaces::keycaps_viewer;
mod keycaps_workspace;
pub(crate) use boardstudio_web_workspaces::keymap;
mod keymap_workspace;
pub(crate) use boardstudio_web_ui_shared::layout_camera;
#[cfg(test)]
mod layout_anchor_badge_tests;
mod layout_bounds;
mod layout_canvas;
pub(crate) use boardstudio_web_layout::component_inspector::layout_component_edits;
#[cfg(test)]
mod layout_field_preview_tests;
#[cfg(all(test, target_arch = "wasm32"))]
mod layout_key_selection_actions_tests;
#[cfg(test)]
mod layout_layers_tests;
#[cfg(test)]
mod layout_remainder_tests;
#[cfg(test)]
mod layout_split_focus_tests;
#[cfg(all(test, target_arch = "wasm32"))]
mod test_mount_helpers;
pub(crate) use boardstudio_web_layout::layout_findings;
pub(crate) use boardstudio_web_layout::layout_findings_state::{
    ReturnTarget as LayoutFindingReturnTarget, layout_finding_is_live,
    layout_finding_return_is_current, source_matches_layout_owner, use_layout_findings_state,
};
// Shared UI vocabulary lives in `boardstudio-web-ui-model`; re-export it here so
// presentation modules keep addressing it as `super::selection`, `super::InstanceSelection`
// and so on.
pub(crate) use boardstudio_web_layout::layout_key_selection_actions;
pub(crate) use boardstudio_web_layout::layout_matrix_relations;
pub(crate) use boardstudio_web_ui_model::selection::{
    active_board_scope_matches, current_layout_owner, layout_owner_is_current,
};
pub(crate) use boardstudio_web_ui_model::state::{
    AppearanceState, CaseGenerationState, CompactPanelState, FieldPreview, FieldPreviewSource,
    FieldPreviewState, InstanceSelection, LayerVisibility, LayoutOwnerIdentity,
    PreferenceStorageWarning, RelationHighlight, ResolvedAppearance, ThemeState, WorkspaceState,
};
pub(crate) use boardstudio_web_ui_model::svg_coordinates::{
    PointerLocation, coordinates, coordinates_at, coordinates_with_scale, pointer_location,
};
pub(crate) use boardstudio_web_ui_model::{instance_selection, selection, spacing_ghost};
pub(crate) use boardstudio_web_ui_shared::panels::browse_parts_workspace;
mod layout_workspace;
pub(crate) use boardstudio_web_case::mechanical_settings;
pub(crate) use boardstudio_web_layout::objects;
pub(crate) use boardstudio_web_layout::outline;
pub(crate) use boardstudio_web_layout::outline_snapping;
pub(crate) use boardstudio_web_layout::part_placement;
pub(crate) use boardstudio_web_parts::parts;
pub(crate) use boardstudio_web_ui_shared::panels;
use boardstudio_web_ui_shared::ui::{
    button::{Button, ButtonVariant},
    field::FieldError,
};
pub(crate) use boardstudio_web_workspaces::library;
mod parts_workspace;
mod setup_project_name;
mod setup_workspace;
pub(crate) use boardstudio_web_pcb::pcb_layers;
pub(crate) use boardstudio_web_pcb::pcb_module_footprints;
pub(crate) use boardstudio_web_pcb::pcb_module_inspector;
pub(crate) use boardstudio_web_pcb::pcb_physical_setup;
pub(crate) use boardstudio_web_pcb::pcb_scene;
pub(crate) use boardstudio_web_pcb::pcb_wiring;
mod pcb_workspace;
mod pending_picks;
mod routing;
pub(crate) use boardstudio_web_case::shared_viewer;
pub(crate) use boardstudio_web_layout::setup_guide;
mod finding_navigation;
mod layout_input;
mod notifications;
mod tree_cell_anchor;
mod view_helpers;
mod workbench;
mod workbench_shortcuts;
mod workspace_composition;
mod workspace_navigation;
mod zmk_firmware_export;

use crate::case_generation_lifecycle::AutomaticCaseGeneration;
use boardstudio_web_layout::canvas_interaction::{
    CanvasEvent, CanvasKey, CanvasMode, GestureSeed, InteractionEffect, LayoutInteraction,
    client_point, focus_svg,
};
pub(crate) use boardstudio_web_layout::companion_placement::companion_placement_projection;
use canvas_layers::CanvasLayers;
pub(crate) use component_inspector::layout_component_inspector_projection;
pub(crate) use finding_navigation::{
    FindingNavigator, current_case_layer_ids, fit_selected_bridge, layout_findings_for_display,
};
pub(crate) use layout_bounds::{
    accepted_board_contours, keycaps_bounds, keymap_bounds, keymap_toolbar_height, pcb_bounds,
};
pub(crate) use layout_matrix_relations::{matrix_context_relations, relation_target_request};
use library::Library;
pub(crate) use mechanical_settings::{
    MechanicalSettings, MechanicalSettingsProps, MechanicalSettingsState,
};
pub(crate) use notifications::RuntimeReportBanner;
use panels::{
    DockLayout, InspectorPanel, ObjectsPanel, PanelMode, PanelSettings, PanelSide,
    use_panel_settings,
};
use parts::{PartsQuery, PartsSelection};
pub(crate) use routing::WorkbenchActions;
use selection::{ReentrancyReset, SelectionAdapter};
use setup_guide::{PendingNewKeyboard, SetupGuideRequest, SetupGuideStage};
pub(crate) use setup_project_name::{SetupProjectNameEdit, use_setup_project_name};
pub(crate) use tree_cell_anchor::{
    OwnedTreeCellAnchor, tree_cell_anchor_for_owner, update_tree_cell_anchor,
};
pub(crate) use view_helpers::{
    design_consumer_view_mode_handler, focus_first_inspector_control_on_next_frame,
    is_compact_viewport, matrix_snap_parameters, pin_inspector_on_desktop, use_latest,
};
use workbench::Editor;
use zmk_firmware_export::use_export_panel_input;

use crate::runtime::Runtime;
use boardstudio_application::{
    AcceptedSnapshot, DirtySlices, Durability, Lifecycle, ReadModel, Scope, SelectionMode,
    TerminalOutcome,
};
use boardstudio_core::model::{
    Contour, EditOperation, Finding as LayoutFinding, Part, Position, Vec2,
};
use boardstudio_web_ui_shared::footprint_graphics::FootprintGraphics;
use dioxus::prelude::*;
use dioxus_web::WebEventExt;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashSet},
    rc::Rc,
};
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{HtmlElement, SvgElement};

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
    let (preference_warning, layers) = workbench::use_workbench_appearance();
    let workbench::RuntimeBundle {
        store,
        project_created,
        pending_new_keyboard,
        new_keyboard_error,
        workspace,
        project_browser,
        return_workspace,
    } = workbench::use_workbench_runtime(runtime.clone(), layers);
    workbench::use_keyboard_creation(
        store,
        pending_new_keyboard,
        project_created,
        new_keyboard_error,
    );
    let workbench::HeaderBundle {
        project_name,
        mut settings_open,
        palette,
        on_undo,
        on_redo,
        on_export,
    } = workbench::use_workbench_header(
        store,
        workspace,
        return_workspace,
        project_browser,
    );
    let layout_input = layout_input::use_layout_input();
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
                    if !workbench_shortcuts::handle_palette_shortcut(palette, &event) {
                        workbench_shortcuts::handle_history_shortcut(runtime.clone(), event);
                    }
                }
            },
            header::Header {
                project_menu: rsx! { library::ProjectHeaderMenu { project_name, on_undo, on_redo, on_export,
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
                div { class: "flex min-h-0 flex-1 flex-col", hidden: project_browser(), Editor {} }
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
    use boardstudio_web_ui_shared::ui::card::Card;
    rsx! {
        Card { class: "block min-h-0 w-full flex-1 overflow-hidden border-0 bg-canvas p-0 [&>[id=m1-library-landing-content]]:grid [&>[id=m1-library-landing-content]]:h-full [&>[id=m1-library-landing-content]]:min-h-0 [&>[id=m1-library-landing-content]]:w-full [&>[id=m1-library-landing-content]]:max-w-none [&>[id=m1-library-landing-content]]:grid-cols-[minmax(0,2.7fr)_minmax(280px,1fr)] [&>[id=m1-library-landing-content]]:gap-0 max-[1100px]:[&>[id=m1-library-landing-content]]:grid-cols-[minmax(0,1.8fr)_minmax(260px,1fr)] max-[760px]:overflow-auto max-[760px]:[&>[id=m1-library-landing-content]]:flex max-[760px]:[&>[id=m1-library-landing-content]]:h-auto max-[760px]:[&>[id=m1-library-landing-content]]:min-h-full max-[760px]:[&>[id=m1-library-landing-content]]:flex-col",
            Library { project_menu: false }
        }
    }
}

fn durability_state(durability: &Durability) -> &'static str {
    match durability {
        Durability::Saved { .. } => "saved",
        Durability::Saving { .. } => "saving",
        Durability::Failed { .. } => "failed",
        _ => "pending",
    }
}
