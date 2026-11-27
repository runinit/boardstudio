//! PCB-owned vertical-slice workspace root and direct `WorkspaceChrome` composition.
mod bounds;
mod interaction;

pub use bounds::pcb_bounds;

use crate::pcb_layers::PcbLayerControls;
use crate::pcb_module_inspector;
use crate::pcb_scene::PcbScene;
use crate::pcb_wiring::{PcbWiringInspector, PcbWiringSource};
use crate::runtime::Runtime;
use boardstudio_application::{AcceptedSnapshot, ReadModel, Scope, SnapshotToken};
use boardstudio_web_ui_model::{
    AppStore, PtrArc, Workspace,
    handoffs::LayoutPlacementBridge,
    selection::{self, SelectionAdapter, active_board_scope_matches},
    state::{
        ActiveSelectionKind, Assembly3dMode, InstanceSelection, LayoutOwnerIdentity,
        TreeCellAnchorSlot,
    },
    tree::{LayoutSelectionKind, TreeContext},
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_surface::{
        CanvasGestureHost, WorkspaceCanvasInput, svg_canvas_viewport, use_workspace_canvas,
    },
    inspector_fields::InspectorSection,
    objects_tree::SharedObjectsTree,
    pcb_wiring::SharedPcbWiring,
    position_inspector::PositionInspector,
    ui::toggle_group::{ToggleGroup, ToggleItem},
    viewport_3d::assembly_viewer::AssemblyViewer3d,
    workbench_actions::{WorkbenchActions, design_consumer_view_mode_handler},
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
use dioxus::prelude::*;
use std::{collections::HashSet, rc::Rc};

#[component]
pub fn PcbWorkspace(
    #[props(default)] toolbar: Option<Element>,
    #[props(default)] toolbar_shelf: Option<Element>,
    #[props(default)] toolbar_shelf_open: bool,
    #[props(default)] objects: Option<Element>,
    #[props(default)] guide: ChromeGuideSlots,
) -> Element {
    let store = use_app_store();
    // Keep the canonical Layout preview warm across this workspace's 2D <-> 3D toggles.
    boardstudio_web_ui_shared::viewport_3d::sources::use_layout_preview_retention(store.runtime());
    let render_scope = store.scope.read().clone();
    let snapshot = store.accepted_snapshot();
    match (render_scope, snapshot) {
        (Some(render_scope), Some(snapshot)) => rsx! {
            PcbWorkspaceBody {
                render_scope,
                snapshot,
                toolbar,
                toolbar_shelf,
                toolbar_shelf_open,
                objects,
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
    toolbar_shelf: Option<Element>,
    toolbar_shelf_open: bool,
    objects: Option<Element>,
    guide: ChromeGuideSlots,
) -> Element {
    let store = use_app_store();
    let runtime = store.runtime();
    let _ = store.snapshot_meta.read();
    let _ = store.document.read();
    let _ = store.selection.read();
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
    let fallback_selection_kind = use_signal(LayoutSelectionKind::default);
    let selection_kind =
        try_use_context::<ActiveSelectionKind>().map_or(fallback_selection_kind, |slot| slot.0);

    let model = Rc::new(runtime.model());
    let document = store.resolved_document_or(&snapshot);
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
    let on_view_mode = design_consumer_view_mode_handler(
        runtime.clone(),
        store.workspace,
        layout_owner.clone(),
        assembly_3d,
    );

    let resolved_doc = PtrArc(document.clone());
    let canvas_out = use_workspace_canvas(WorkspaceCanvasInput {
        store,
        model: &model,
        snapshot: &snapshot,
        document,
        scene,
        render_scope: &render_scope,
        layout_owner: &layout_owner,
        active_workspace: Workspace::Pcb,
        assembly_3d,
        gesture_host: Some(&gesture_host),
        workspace_bounds: pcb_bounds(&snapshot, &render_scope),
        selection_bounds: None,
    });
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

    let objects = objects.unwrap_or_else(|| {
        rsx! {
            SharedObjectsTree {
                selected_context: adapter.selected_context,
                on_select: actions.select_tree,
                on_navigate: actions.navigate,
                on_nudge: actions.nudge_tree,
                placement_error: (placement_bridge.error)(),
            }
        }
    });

    let on_part_hit = interaction::part_hit(
        store,
        adapter.clone(),
        render_scope.clone(),
        snapshot.token,
        layout_owner.clone(),
        tree_cell_anchor.clone(),
        selection_kind,
    );
    let on_part_pointer_down = interaction::part_pointer_down(interaction::PartPointerDownInput {
        store,
        adapter: adapter.clone(),
        scope: render_scope.clone(),
        svg: canvas_out.svg,
        owner: layout_owner,
        accepted_token: snapshot.token,
        accepted_revision: snapshot.document.revision,
        tree_cell_anchor,
        gesture_host: gesture_host.clone(),
        bounds: &canvas_out.scene_bounds,
        selection_kind,
    });
    let on_empty_hit = interaction::empty_hit(
        store,
        adapter,
        render_scope.clone(),
        snapshot.token,
        gesture_host,
    );

    let focused_finding =
        try_use_context::<boardstudio_web_ui_shared::findings_inspector::FindingNavigator>()
            .and_then(|nav| nav.current_focused_finding());
    let (canvas, layers) = pcb_stage(
        assembly_3d(),
        actions.select_module,
        focused_finding,
        || {
            let canvas = rsx! {
                section { class: "flex min-h-0 min-w-0 flex-1", "aria-label": "PCB workspace",
                    {svg_canvas_viewport(
                        "block h-full min-h-[250px] min-w-0 w-full flex-1 touch-none bg-canvas max-[760px]:min-h-0",
                        "PCB layout; select a part with click, Enter, or Space, hold Space and drag to pan, or use the mouse wheel to zoom",
                        canvas_out.scene_bounds.bounds,
                        canvas_out.handlers,
                        Some(on_empty_hit),
                        rsx! {
                            PcbScene {
                                snapshot: snapshot.clone(), document: resolved_doc.clone(), scope: render_scope.clone(), selected_ids: model.selected_part_ids.clone(), generation: render_scope.scope_epoch,
                                on_part_hit, on_part_pointer_down, on_module_select: actions.select_module,
                            }
                        },
                    )}
                }
            };
            let layers = rsx! {
                PcbLayerControls {
                    initially_open: false,
                    snapshot,
                    document: resolved_doc,
                    scope: render_scope,
                }
            };
            (canvas, layers)
        },
    );

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Pcb,
            objects: Some(objects),
            layers,
            inspector: Some(inspector),
            toolbar,
            toolbar_shelf,
            toolbar_shelf_open,
            canvas,
            status: Some(canvas_out.dock_state.render(None, Some(assembly_3d()), Some(on_view_mode))),
            guide,
        }
    }
}

fn pcb_stage(
    assembly_3d: bool,
    on_mounted_module_pick: EventHandler<String>,
    focused_finding: Option<boardstudio_web_ui_model::finding_navigation::FocusedFinding>,
    render_2d: impl FnOnce() -> (Element, Element),
) -> (Element, Option<Element>) {
    if assembly_3d {
        let canvas = rsx! {
            div {
                id: "stage-3d",
                class: "stage-layer stage-layer-3d",
                "data-stage-mode": "3d",
                AssemblyViewer3d {
                    focused_finding,
                    on_mounted_module_pick: Some(on_mounted_module_pick),
                }
            }
        };
        (canvas, None)
    } else {
        let (canvas, layers) = render_2d();
        let stage = rsx! {
            div {
                id: "stage-2d",
                class: "stage-layer stage-layer-2d",
                "data-stage-mode": "2d",
                {canvas}
            }
        };
        (stage, Some(layers))
    }
}

#[component]
fn PcbInspector(selected: bool, children: Element) -> Element {
    let mut wiring = use_signal(|| true);
    rsx! {
        section { class: "flex flex-col gap-3 px-3.5 py-2.5", aria_label: "PCB inspector",
            ToggleGroup { class: "od-choice-row w-full", aria_label: "PCB inspector mode", horizontal: true,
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

#[cfg(test)]
mod tests {
    use super::*;
    use dioxus::dioxus_core::{TemplateAttribute, TemplateNode};

    #[test]
    fn pcb_mode_switch_removes_and_restores_layer_controls_with_the_svg_stage() {
        fn fixture() -> Element {
            let pick = use_callback(|_: String| {});
            for (assembly_3d, mode, id) in [
                (false, "2d", "stage-2d"),
                (true, "3d", "stage-3d"),
                (false, "2d", "stage-2d"),
            ] {
                let (stage, layers) = pcb_stage(assembly_3d, pick, None, || {
                    assert!(!assembly_3d, "3D must skip the SVG and PCB layer controls");
                    (rsx! { svg {} }, rsx! { button {} })
                });
                assert_eq!(layers.is_some(), !assembly_3d);
                let stage = stage.expect("stage");
                let [TemplateNode::Element { attrs, .. }] = stage.template.roots else {
                    panic!("expected one stage container");
                };
                for (name, value) in [("id", id), ("data-stage-mode", mode)] {
                    assert!(attrs.iter().any(|attr| matches!(
                        attr,
                        TemplateAttribute::Static { name: n, value: v, .. } if *n == name && *v == value
                    )));
                }
            }
            rsx! {}
        }
        VirtualDom::new(fixture).rebuild_in_place();
    }
}
