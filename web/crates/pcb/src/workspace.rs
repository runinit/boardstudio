//! PCB-owned vertical-slice workspace root and direct `WorkspaceChrome` composition.
mod bounds;
mod interaction;

pub use bounds::pcb_bounds;

use crate::pcb_layers::PcbLayerControls;
use crate::pcb_module_inspector;
use crate::pcb_scene::{PcbPartHit, PcbPartPointerDown, PcbScene};
use crate::pcb_wiring::{PcbWiringInspector, PcbWiringSource};
use crate::runtime::Runtime;
use boardstudio_application::{
    AcceptedSnapshot, Durability, Lifecycle, ReadModel, Scope, SnapshotToken,
};
use boardstudio_model::model::{Part, ProjectDoc};
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    finding_navigation::{layout_findings_for_display, presented_findings},
    handoffs::LayoutPlacementBridge,
    selection::{self, SelectionAdapter, active_board_scope_matches},
    state::{
        ActiveSelectionKind, Assembly3dMode, InstanceSelection, LayoutOwnerIdentity,
        TreeCellAnchorSlot,
    },
    tree::{LayoutSelectionKind, TreeContext, TreeSelectRequest},
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_status_footer::StatusFooter,
    canvas_surface::{
        CameraActionsInput, CanvasEventHandlers, CanvasGestureHost, FooterBoundsInput,
        SceneBoundsInput, camera_actions, camera_commands, default_toolbar_height, footer_bounds,
        use_scene_bounds, use_svg_surface,
    },
    findings_inspector::FindingNavigator,
    inspector_fields::InspectorSection,
    objects_tree::SharedObjectsTree,
    panels::WorkspacePanelSettings,
    pcb_wiring::SharedPcbWiring,
    position_inspector::PositionInspector,
    ui::command::use_commands,
    ui::toggle_group::{ToggleGroup, ToggleItem},
    workbench_actions::WorkbenchActions,
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
use dioxus::prelude::*;
use std::{collections::HashSet, rc::Rc};

#[component]
pub fn PcbWorkspace(
    #[props(default)] toolbar: Option<Element>,
    #[props(default)] objects_top_slot: Option<Element>,
    #[props(default)] on_open_module_in_parts: Option<EventHandler<(Scope, String)>>,
    #[props(default)] guide: ChromeGuideSlots,
) -> Element {
    let store = use_app_store();
    let render_scope = store.scope.read().clone();
    let snapshot = store.accepted_snapshot();
    match (render_scope, snapshot) {
        (Some(render_scope), Some(snapshot)) => rsx! {
            PcbWorkspaceBody {
                render_scope,
                snapshot,
                toolbar,
                objects_top_slot,
                on_open_module_in_parts,
                guide,
            }
        },
        _ => rsx! {},
    }
}

#[component]
fn PcbWorkspaceBody(
    render_scope: Scope,
    snapshot: AcceptedSnapshot,
    toolbar: Option<Element>,
    objects_top_slot: Option<Element>,
    on_open_module_in_parts: Option<EventHandler<(Scope, String)>>,
    guide: ChromeGuideSlots,
) -> Element {
    let store = use_app_store();
    let runtime = store.runtime();
    let _ = store.snapshot_meta.read();
    let _ = store.document.read();
    let _ = store.selection.read();
    let _ = store.camera.read();
    let _ = store.display_preview.read();
    let _ = store.snap_guide.read();
    let _ = store.layers.hidden.read();
    let _ = store.layers.modules_hidden.read();
    let _ = store.layers.footprints.read();
    let _ = store.instance_selection.0.read();
    let _ = store.workspace.read();
    let _ = store.panels.objects_open.read();
    let _ = store.panels.inspector_open.read();

    let adapter = use_context::<SelectionAdapter>();
    let actions = use_context::<WorkbenchActions>();
    let gesture_host = use_context::<CanvasGestureHost>();
    let wiring = use_context::<SharedPcbWiring>();
    let placement_bridge = use_context::<LayoutPlacementBridge>();
    let assembly_3d = use_context::<Assembly3dMode>().0;
    let tree_cell_anchor = use_context::<TreeCellAnchorSlot>().0;
    let panel_settings = use_context::<WorkspacePanelSettings>();
    let _finding_navigator = try_use_context::<FindingNavigator>();
    let fallback_selection_kind = use_signal(LayoutSelectionKind::default);
    let selection_kind =
        try_use_context::<ActiveSelectionKind>().map_or(fallback_selection_kind, |slot| slot.0);

    let model = Rc::new(runtime.model());
    let document = store
        .resolved_document
        .read()
        .as_ref()
        .map(|doc| doc.0.clone())
        .unwrap_or_else(|| snapshot.document.clone());
    let scene = model
        .display_preview
        .clone()
        .unwrap_or_else(|| snapshot.scene.clone());

    let layout_owner = LayoutOwnerIdentity {
        scope: Some(render_scope.clone()),
        token: Some(snapshot.token),
        revision: Some(snapshot.document.revision),
        workspace: (store.workspace)(),
    };

    let visible = board_visible_parts(&document, &model.active_board_id);
    let visible_positions = visible_positions(&visible);
    let active_part_position = model.selected_part_ids.first().and_then(|selected_id| {
        visible
            .iter()
            .find(|part| part.id == *selected_id)
            .map(|part| {
                scene
                    .transforms
                    .iter()
                    .find(|transform| transform.id == part.id)
                    .map(|transform| transform.pose.at)
                    .unwrap_or(part.pose.at)
            })
    });

    let (svg_surface, mount) = use_svg_surface(runtime.clone(), false);
    let scene_bounds = use_scene_bounds(SceneBoundsInput {
        enabled: true,
        model: &model,
        snapshot: &snapshot,
        document: document.clone(),
        scene: scene.clone(),
        render_scope: render_scope.clone(),
        active_workspace: Workspace::Pcb,
        workspace_bounds: pcb_bounds(&snapshot, &render_scope),
        visible_positions,
        layout_assembly_3d: assembly_3d,
        svg: svg_surface.svg.clone(),
        zoom_surface_size: svg_surface.surface_size,
    });
    let footer = footer_bounds(FooterBoundsInput {
        min_x: scene_bounds.min_x,
        max_x: scene_bounds.max_x,
        min_y: scene_bounds.min_y,
        max_y: scene_bounds.max_y,
        workspace_rect_bounds: scene_bounds.workspace_rect_bounds,
        displayed_layout_bounds: scene_bounds.displayed_layout_bounds,
        active_workspace: Workspace::Pcb,
        selection_bounds: None,
        document: document.clone(),
        scene: scene.clone(),
        board_id: render_scope.board_id.clone(),
        model: &model,
    });
    let cam_actions = camera_actions(CameraActionsInput {
        store,
        layout_owner: &layout_owner,
        render_scope: &render_scope,
        snapshot: &snapshot,
        svg: &svg_surface.svg,
        footer: &footer,
        bounds: &scene_bounds,
        selection_ids: &model.selected_part_ids,
        toolbar_height: default_toolbar_height,
    });
    use_commands(if assembly_3d() {
        Vec::new()
    } else {
        camera_commands(cam_actions).collect()
    });

    let handlers = (gesture_host.make_handlers)(
        svg_surface.svg.clone(),
        render_scope.clone(),
        layout_owner.clone(),
        scene_bounds.canvas_bounds(),
        mount,
    );

    let pcb_wiring_source = pcb_source(store, &model, layout_owner.scope.clone(), &snapshot);
    let resolution = wiring.current_resolution(&runtime, true);
    let pcb_wiring_edit_board = on_pcb_wiring_edit_board_handler(
        runtime.clone(),
        adapter.clone(),
        render_scope.clone(),
        snapshot.token,
        store.workspace,
        store.instance_selection,
    );

    let selected_tree_context = selection::current_tree_context(&adapter, &model, &render_scope);
    let selected_module = selected_tree_context.as_ref().and_then(|selected| {
        if selected.scope != render_scope {
            return None;
        }
        match &selected.context {
            TreeContext::MountedModule {
                board_id,
                module_id,
            } if board_id == &render_scope.board_id => Some(module_id.clone()),
            _ => None,
        }
    });

    let inspector = if let Some(module_id) = selected_module {
        pcb_module_inspector::inspector(pcb_module_inspector::InspectorInput {
            runtime: runtime.clone(),
            snapshot: snapshot.clone(),
            scope: render_scope.clone(),
            module_id,
            selected_context: adapter.selected_context,
            on_place_component: placement_bridge.on_place_component,
        })
    } else if let Some(source) = pcb_wiring_source {
        rsx! {
            PcbInspector { selected: source.active_part_id.is_some(),
                PcbWiringInspector {
                    board_overview: true,
                    source,
                    resolution,
                    on_choose_controller: placement_bridge.on_choose_controller,
                    on_edit_board_wiring: pcb_wiring_edit_board,
                }
            }
        }
    } else {
        rsx! {}
    };

    let on_select = pcb_add_outline_select_handler(
        runtime.clone(),
        store.workspace,
        layout_owner.clone(),
        assembly_3d,
        actions.select_tree,
    );
    let objects = rsx! {
        div {
            SharedObjectsTree {
                selected_context: adapter.selected_context,
                on_select,
                on_navigate: actions.navigate,
                on_nudge: actions.nudge_tree,
                top_slot: objects_top_slot,
                placement_error: (placement_bridge.error)(),
            }
        }
    };

    let on_part_hit = interaction::part_hit(interaction::PartHitInput {
        store,
        adapter: adapter.clone(),
        scope: render_scope.clone(),
        token: snapshot.token,
        owner: layout_owner.clone(),
        tree_cell_anchor: tree_cell_anchor.clone(),
        selection_kind,
    });
    let on_part_pointer_down = interaction::part_pointer_down(interaction::PartPointerDownInput {
        store,
        adapter: adapter.clone(),
        scope: render_scope.clone(),
        svg: svg_surface.svg.clone(),
        owner: layout_owner,
        accepted_token: snapshot.token,
        accepted_revision: snapshot.document.revision,
        tree_cell_anchor,
        gesture_host: gesture_host.clone(),
        bounds: &scene_bounds,
        selection_kind,
    });
    let on_empty_hit = interaction::empty_hit(
        store,
        adapter.clone(),
        render_scope.clone(),
        snapshot.token,
        gesture_host,
    );
    let on_module_select =
        interaction::mounted_module_select_handler(interaction::MountedModuleSelectInput {
            runtime: runtime.clone(),
            adapter,
            scope: render_scope.clone(),
            token: snapshot.token,
            revision: snapshot.document.revision,
            inspect_open: store.panels.inspector_open,
            workspace: store.workspace,
            instance_selection: store.instance_selection,
            objects_open: store.panels.objects_open,
            objects_panel_settings: panel_settings.objects,
            on_open_module_in_parts,
            fallback_select_module: actions.select_module,
        });

    let canvas = pcb_canvas(CanvasInput {
        snapshot: snapshot.clone(),
        scope: render_scope.clone(),
        view_box: scene_bounds.view_box,
        selected_ids: model.selected_part_ids.clone(),
        generation: render_scope.scope_epoch,
        handlers,
        on_empty_hit,
        on_part_hit,
        on_part_pointer_down,
        on_module_select,
    });

    let layers = rsx! {
        PcbLayerControls {
            initially_open: false,
            snapshot: snapshot.clone(),
            scope: render_scope,
        }
    };

    let toolbar = toolbar.map(|content| {
        rsx! {
            div {
                class: "pointer-events-none absolute inset-0 z-[12] [container:layout-toolbar/inline-size]",
                "data-workspace-toolbar": "pcb",
                div {
                    class: "pointer-events-none absolute inset-x-3 top-3 max-[760px]:inset-x-2 max-[760px]:top-2",
                    {content}
                }
            }
        }
    });

    let findings = layout_findings_for_display(
        &snapshot.scene.findings,
        model
            .display_preview
            .as_ref()
            .map(|preview| preview.findings.as_slice()),
    );
    let status_footer = StatusFooter {
        count: presented_findings(&findings, &document).len(),
        part_position: active_part_position,
    };
    let status = if assembly_3d() {
        status_footer.summary(model.camera.zoom)
    } else {
        status_footer.controls(
            footer.footer_selection_available,
            scene_bounds.zoom_percent,
            &model,
            cam_actions,
        )
    };

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Pcb,
            objects: Some(objects),
            layers: Some(layers),
            inspector: Some(inspector),
            toolbar,
            canvas,
            status: Some(status),
            guide,
        }
    }
}

struct CanvasInput {
    snapshot: AcceptedSnapshot,
    scope: Scope,
    view_box: String,
    selected_ids: Vec<String>,
    generation: u64,
    handlers: CanvasEventHandlers,
    on_empty_hit: EventHandler<PointerEvent>,
    on_part_hit: EventHandler<PcbPartHit>,
    on_part_pointer_down: EventHandler<PcbPartPointerDown>,
    on_module_select: EventHandler<String>,
}

fn pcb_canvas(i: CanvasInput) -> Element {
    let h = i.handlers;
    rsx! {
        section { class: "flex min-h-0 min-w-0 flex-1", "aria-label": "PCB workspace",
            svg {
                class: "block h-full min-h-[250px] min-w-0 w-full flex-1 touch-none bg-canvas max-[760px]:min-h-0",
                view_box: "{i.view_box}", preserve_aspect_ratio: "xMidYMid meet", tabindex: "0", role: "group",
                "aria-label": "PCB layout; select a part with click, Enter, or Space, hold Space and drag to pan, or use the mouse wheel to zoom",
                onmounted: h.mount,
                onpointerdown: move |e: PointerEvent| { h.start_pan.call(e.clone()); i.on_empty_hit.call(e); },
                onpointermove: h.move_pointer, onpointerup: h.end_pointer, onpointercancel: h.cancel_pointer,
                onlostpointercapture: h.lost_capture, onkeydown: h.keyboard, onkeyup: h.key_up, onwheel: h.wheel,
                g { transform: "scale(1,-1)",
                    PcbScene {
                        snapshot: i.snapshot, scope: i.scope, selected_ids: i.selected_ids, generation: i.generation,
                        on_part_hit: i.on_part_hit, on_part_pointer_down: i.on_part_pointer_down, on_module_select: i.on_module_select,
                    }
                }
            }
        }
    }
}

#[component]
fn PcbInspector(selected: bool, children: Element) -> Element {
    let mut wiring = use_signal(|| true);
    rsx! {
        section { aria_label: "PCB inspector",
            ToggleGroup { class: "mb-4 flex gap-0 border-b border-border", aria_label: "PCB inspector mode", horizontal: true,
                pressed: Some([if wiring() { 1usize } else { 0usize }].into_iter().collect()),
                on_pressed_change: move |p: HashSet<usize>| {
                    if p.contains(&1) { wiring.set(true); } else if p.contains(&0) && selected { wiring.set(false); }
                },
                ToggleItem { index: 0usize, disabled: !selected, "Selection" }
                ToggleItem { index: 1usize, "Routing & nets" }
            }
            div { hidden: wiring(), inert: wiring().then_some(""),
                InspectorSection { title: "Position", default_open: true, PositionInspector {} }
            }
            div { hidden: !wiring(), inert: (!wiring()).then_some(""), {children} }
        }
    }
}

pub fn pcb_source(
    store: AppStore,
    model: &ReadModel,
    current_scope: Option<Scope>,
    snapshot: &AcceptedSnapshot,
) -> Option<PcbWiringSource> {
    let instance_selection = store.instance_selection;
    current_scope
        .as_ref()
        .filter(|scope| {
            active_board_scope_matches(model, scope) && instance_selection.is_current(model)
        })
        .and_then(|scope| {
            let board_scope = scope.with_board_only();
            PcbWiringSource::new(
                snapshot,
                &board_scope,
                scope,
                model.selected_part_ids.first().map(String::as_str),
            )
        })
}

fn board_visible_parts<'a>(document: &'a ProjectDoc, active_board_id: &str) -> Vec<&'a Part> {
    let board_part_ids: HashSet<&str> = document
        .boards
        .iter()
        .find(|board| board.id == active_board_id)
        .into_iter()
        .flat_map(|board| board.part_ids.iter().map(String::as_str))
        .collect();
    document
        .parts
        .iter()
        .filter(|part| board_part_ids.contains(part.id.as_str()))
        .collect()
}

fn visible_positions(visible: &[&Part]) -> Option<(f64, f64, f64, f64)> {
    let mut points = visible.iter().map(|part| part.pose.at);
    let first = points.next()?;
    Some(points.fold(
        (first.x, first.x, first.y, first.y),
        |(min_x, max_x, min_y, max_y), point| {
            (
                min_x.min(point.x),
                max_x.max(point.x),
                min_y.min(point.y),
                max_y.max(point.y),
            )
        },
    ))
}

fn pcb_add_layout_owner_is_current(
    runtime: &Runtime,
    workspace: Signal<Workspace>,
    owner: &LayoutOwnerIdentity,
) -> bool {
    let Some(scoped) = owner.scoped_owner() else {
        return false;
    };
    if !scoped.matches_model(
        &runtime.model(),
        runtime.scope().as_ref(),
        Some(workspace()),
    ) {
        return false;
    }
    let m = runtime.model();
    let rev = scoped.revision;
    m.lifecycle == Lifecycle::Ready
        && matches!(
            m.durability,
            Durability::Saved { revision } | Durability::Saving { revision } if revision == rev
        )
        && m.display_preview.is_none()
        && m.gesture.is_none()
        && m.accepted.as_ref().is_some_and(|s| {
            s.document
                .boards
                .iter()
                .any(|b| b.id == scoped.scope.board_id)
        })
}

fn pcb_add_outline_select_handler(
    runtime: Rc<Runtime>,
    mut workspace: Signal<Workspace>,
    owner: LayoutOwnerIdentity,
    mut assembly_3d: Signal<bool>,
    on_select: EventHandler<TreeSelectRequest>,
) -> EventHandler<TreeSelectRequest> {
    use_callback(move |req: TreeSelectRequest| {
        let TreeContext::Outline { board_id } = &req.context else {
            on_select.call(req);
            return;
        };
        if owner
            .scope
            .as_ref()
            .is_some_and(|s| board_id == &s.board_id && req.scope == *s)
            && pcb_add_layout_owner_is_current(&runtime, workspace, &owner)
        {
            workspace.set(Workspace::Layout);
            assembly_3d.set(false);
            on_select.call(req);
        }
    })
}

fn on_pcb_wiring_edit_board_handler(
    runtime: Rc<Runtime>,
    adapter: SelectionAdapter,
    scope: Scope,
    token: SnapshotToken,
    workspace: Signal<Workspace>,
    instance_selection: InstanceSelection,
) -> EventHandler<()> {
    use_callback(move |()| {
        if workspace() != Workspace::Pcb || runtime.scope().as_ref() != Some(&scope) {
            return;
        }
        let model = runtime.model();
        if !active_board_scope_matches(&model, &scope) || !instance_selection.is_current(&model) {
            return;
        }
        let Some(snapshot) = model
            .accepted
            .as_ref()
            .filter(|snapshot| snapshot.token == token)
        else {
            return;
        };
        if !snapshot
            .document
            .boards
            .iter()
            .any(|board| board.id == scope.board_id)
        {
            return;
        }
        selection::clear_selection(&runtime, &adapter);
    })
}
