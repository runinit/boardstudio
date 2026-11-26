#[cfg(target_arch = "wasm32")]
use crate::runtime::Runtime;
#[cfg(target_arch = "wasm32")]
use boardstudio_application::{ReadModel, Scope, SelectionMode};
#[cfg(target_arch = "wasm32")]
use boardstudio_web_layout_core::mirror_links;
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_shared::objects_tree::SharedObjectsTree;
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_shared::ui::{
    button::{Button, ButtonVariant},
    collapsible::{Collapsible, CollapsibleContent, CollapsibleTrigger},
    icons::ChevronDown,
    item::Item,
};
#[cfg(target_arch = "wasm32")]
use dioxus::prelude::*;
#[cfg(target_arch = "wasm32")]
use existing_half::use_existing_half;
#[cfg(target_arch = "wasm32")]
use std::{collections::BTreeSet, rc::Rc};

#[cfg(target_arch = "wasm32")]
mod add_matrix_surface;
#[cfg(target_arch = "wasm32")]
mod existing_half;
#[cfg(target_arch = "wasm32")]
mod keycap_size;
#[cfg(target_arch = "wasm32")]
mod layout_align;
#[cfg(target_arch = "wasm32")]
mod layout_anchor_pick;
#[cfg(target_arch = "wasm32")]
mod layout_rail;
#[cfg(target_arch = "wasm32")]
mod layout_rail_chrome;
#[cfg(target_arch = "wasm32")]
mod layout_rail_menu;
mod workspace_state;
pub use workspace_state::{
    ComponentInspectorDraftEntry, ComponentInspectorDraftOwner, ComponentInspectorDrafts,
    LayoutInspectorTab, LayoutWorkspaceState, use_layout_workspace_state,
};
#[cfg(target_arch = "wasm32")]
mod layout_toolbar;
#[cfg(target_arch = "wasm32")]
mod matrix_inspector;
#[cfg(any(target_arch = "wasm32", test))]
mod matrix_preparation;
#[cfg(target_arch = "wasm32")]
mod matrix_preset;
#[cfg(target_arch = "wasm32")]
mod matrix_setup;
#[cfg(any(target_arch = "wasm32", test))]
mod matrix_setup_controller;
#[cfg(target_arch = "wasm32")]
mod matrix_setup_fields;
#[cfg(target_arch = "wasm32")]
mod matrix_transform;
#[cfg(target_arch = "wasm32")]
mod mirrored_pair;
#[cfg(target_arch = "wasm32")]
pub use add_matrix_surface::{AddMatrixMode, AddMatrixSurface};
pub use boardstudio_web_layout_core::layout_rail_tool::transform_tools;
pub use boardstudio_web_layout_core::layout_selection_kind::LayoutSelectionKind;
use boardstudio_web_ui_model::tree;
#[cfg(target_arch = "wasm32")]
pub use existing_half::{ExistingHalfController, ExistingHalfSetup};
#[cfg(target_arch = "wasm32")]
pub use keycap_size::{KeySizeControls, KeySizeState, use_key_size};
#[cfg(target_arch = "wasm32")]
pub use layout_align::{AlignCommand, AlignReference, LayoutAlignState, use_canvas_align};
#[cfg(target_arch = "wasm32")]
pub use layout_anchor_pick::{AnchorPickOwner, LayoutAnchorPickOverlay};
#[cfg(target_arch = "wasm32")]
pub use layout_rail::{
    LayoutRailOverlay, LayoutTransformRuntime, LayoutTransformTool, RailTarget, ToolActivation,
    activate_transform_tool,
};
#[cfg(target_arch = "wasm32")]
pub use layout_rail_menu::{
    LayoutContextActionToolbar, LayoutTransformActions, LayoutTransformToolbar,
};
#[cfg(target_arch = "wasm32")]
pub use layout_toolbar::{
    GestureSnapInputs, LayoutCanvasGridStyle, LayoutCommandMenu, LayoutCommandPill, LayoutSnapDock,
    LayoutSnapIntent, LayoutSnapSettings, TreeCellAnchor, context_for_selection_kind,
    gesture_snap_inputs, layout_canvas_grid_style, snap_label as layout_snap_label,
};
#[cfg(target_arch = "wasm32")]
pub use matrix_inspector::{MatrixInspector, MatrixInspectorHandle, use_matrix_inspector};
#[cfg(target_arch = "wasm32")]
pub use matrix_preset::{
    MatrixPreset, SwitchOrientation as MatrixSwitchOrientation, matrix_with_preset,
};
#[cfg(target_arch = "wasm32")]
pub use matrix_setup::{
    MatrixPlacementInput, MatrixPlacementMove, MatrixPlacementSession, MatrixPlacementSource,
    MatrixSetup, MatrixSetupController, MatrixSetupCreateRequest, MatrixSetupOwner,
    MatrixSetupProjection, use_matrix_placement,
};
#[cfg(target_arch = "wasm32")]
pub use matrix_setup_controller::use_matrix_setup;
#[cfg(target_arch = "wasm32")]
pub use matrix_transform::{
    DepartureControl, MatrixTransformController, MatrixTransformInspector,
    MatrixTransformInspectorOwner, MatrixTransformProjection, SelectionDeleteControl,
    use_workspace_matrix_transform,
};
#[cfg(target_arch = "wasm32")]
pub use mirrored_pair::{
    MirroredPairCanvasOverlay, MirroredPairCreated, MirroredPairMove, MirroredPairSession,
    use_mirrored_pair,
};
#[cfg(all(not(target_arch = "wasm32"), test))]
pub use tree::resolve_selection;
pub use tree::{ScopedTreeContext, TreeContext};

#[cfg(all(not(target_arch = "wasm32"), test))]
mod test_fixtures {
    use crate::runtime::Runtime;
    use boardstudio_core::model::{Board, ProjectDoc};
    pub use boardstudio_web_catalogue::matrix_setup_operation::test_catalogue::catalogue;
    use std::rc::Rc;

    /// An empty saved document with one board, optionally carrying the
    /// single configured physical instance the setup owners admit.
    pub fn board_document(id: &str, revision: u64, with_instance: bool) -> ProjectDoc {
        let mut document = ProjectDoc::empty(id, id);
        document.revision = revision;
        document.boards.push(Board {
            id: "board".into(),
            name: "Board".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        if with_instance {
            document.hardware = Some(
                serde_json::from_value(serde_json::json!({"instances":[{
                    "id":"primary", "name":"Primary", "boardId":"board", "half":"single", "role":"standalone", "flipped":false, "constructionLinked":false
                }]})).unwrap(),
            );
        }
        document
    }

    /// Open `board_document` on the headless test Runtime.
    pub fn open_board_document(
        runtime: &Rc<Runtime>,
        id: &str,
        revision: u64,
        with_instance: bool,
    ) {
        let _ = runtime.open_project(board_document(id, revision, with_instance));
    }
}

#[cfg(target_arch = "wasm32")]
impl From<TreeSelectRequest> for super::selection::ContextRequest {
    fn from(request: TreeSelectRequest) -> Self {
        Self {
            scope: request.scope,
            context: request.context,
            mode: request.mode,
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[derive(Clone, Debug, PartialEq)]
pub struct TreeSelectRequest {
    pub scope: Scope,
    pub context: TreeContext,
    pub mode: SelectionMode,
    pub outline_action: Option<super::outline_lifecycle::OutlineAction>,
}

#[cfg(target_arch = "wasm32")]
pub use boardstudio_web_ui_model::tree::TreeNudgeRequest;

#[cfg(target_arch = "wasm32")]
pub fn resolve_selection(model: &ReadModel, context: &TreeContext) -> Option<Vec<String>> {
    tree::resolve_selection(model, context)
}

#[cfg(target_arch = "wasm32")]
pub fn context_for_part(model: &ReadModel, part_id: &str) -> Option<TreeContext> {
    tree::context_for_part(model, part_id)
}

#[cfg(target_arch = "wasm32")]
pub fn component_context_for_finding_part(model: &ReadModel, part_id: &str) -> Option<TreeContext> {
    tree::component_context_for_finding_part(model, part_id)
}

#[cfg(target_arch = "wasm32")]
pub fn context_for_cell(
    model: &ReadModel,
    matrix_id: &str,
    row: u32,
    column: u32,
) -> Option<TreeContext> {
    tree::context_for_cell(model, matrix_id, row, column)
}

/// The matrix a tree selection belongs to, when it names one. Matrix, row,
/// column, key and component selections all carry their matrix identity.
#[cfg(target_arch = "wasm32")]
pub fn matrix_id_for_context(context: &TreeContext) -> Option<&str> {
    match context {
        TreeContext::Matrix { matrix_id }
        | TreeContext::Row { matrix_id, .. }
        | TreeContext::Column { matrix_id, .. }
        | TreeContext::Key { matrix_id, .. } => Some(matrix_id),
        TreeContext::Component {
            matrix_id: Some(matrix_id),
            ..
        } => Some(matrix_id),
        _ => None,
    }
}

#[cfg(target_arch = "wasm32")]
pub use boardstudio_web_ui_model::tree::matrix_visible_on_board;

#[cfg(target_arch = "wasm32")]
pub fn context_label(model: &ReadModel, context: &TreeContext) -> Option<String> {
    tree::context_label(model, context)
}

#[cfg(target_arch = "wasm32")]
#[component]
pub fn Objects(
    selected_context: Signal<Option<ScopedTreeContext>>,
    on_select: EventHandler<TreeSelectRequest>,
    on_navigate: EventHandler<(Scope, String, Option<String>)>,
    on_nudge: EventHandler<TreeNudgeRequest>,
    matrix_setup: Option<MatrixSetupController>,
    pair_created: Option<Signal<Option<MirroredPairCreated>>>,
    on_place_component: Option<
        EventHandler<boardstudio_web_ui_model::state::ComponentPlacementAction>,
    >,
    layout_target: Option<Signal<Option<String>>>,
    parts_query: Option<super::parts::PartsQuery>,
    on_browse_parts: Option<EventHandler<()>>,
    placement_error: Option<String>,
    matrix_inspector: Option<MatrixInspectorHandle>,
    add_object_menu_open: Option<Signal<bool>>,
) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let workspace = use_context::<super::WorkspaceState>().0;
    let store = boardstudio_web_ui_model::try_use_app_store();
    if let Some(store) = store {
        let _ = store.scope.read();
        let _ = store.selection.read();
        let _ = store.scene.read();
        let _ = store.snapshot_meta.read();
    }
    let existing_half = use_existing_half(runtime.clone(), workspace);
    let existing_half_active = existing_half.projection.is_some();
    let local_pair_created = use_signal(|| None::<MirroredPairCreated>);
    let pair_created = pair_created.unwrap_or(local_pair_created);
    let model = runtime.model();
    let Some(snapshot) = model.accepted.as_ref() else {
        return rsx! {};
    };
    let document = store
        .and_then(|store| (store.resolved_document)())
        .map(|doc| doc.0)
        .unwrap_or_else(|| snapshot.document.clone());
    let board_id = model.active_board_id.clone();
    let active_scope = runtime.scope();

    let created_pair = pair_created();
    let extra_expanded = created_pair
        .as_ref()
        .filter(|created| {
            created.scope.session_epoch == snapshot.session_epoch
                && created.scope.document_id == document.id
                && created.scope.board_id == board_id
        })
        .map(|created| BTreeSet::from(pair_expansion_ids(created)));
    let on_toggle_extra = {
        let mut pair_created = pair_created;
        let has_extra = extra_expanded.is_some();
        use_callback(move |()| {
            if has_extra && pair_created.peek().is_some() {
                pair_created.set(None);
            }
        })
    };

    let current_context = selected_context.read().clone().filter(|selected| {
        active_scope.as_ref() == Some(&selected.scope)
            && super::selection::context_is_current(&model, &selected.scope, &selected.context)
    });
    let selected_matrix_action = current_context.as_ref().and_then(|selected| {
        let matrix_id = matrix_id_for_context(&selected.context)?;
        let matrix = document.matrices.iter().find(|m| m.id == matrix_id)?;
        let matrix_context = TreeContext::Matrix {
            matrix_id: matrix.id.clone(),
        };
        Some((
            selected.scope.clone(),
            matrix.id.clone(),
            tree::context_label(&model, &matrix_context).unwrap_or_else(|| {
                matrix
                    .name
                    .clone()
                    .unwrap_or_else(|| "Selected matrix".into())
            }),
        ))
    });

    let local_add_menu_open = use_signal(|| false);
    let use_external_add_action = add_object_menu_open.is_some();
    let add_menu_open = add_object_menu_open.unwrap_or(local_add_menu_open);
    let add_menu_owner = (
        snapshot.session_epoch,
        document.id.clone(),
        board_id.clone(),
        workspace(),
    );
    // Owner-tagged menu state: the menu reads closed on a new owner without
    // any render-time signal write. CopyValue refreshes are non-reactive; the
    // tag converges on every signal change (including external opens) and on
    // every owned write through set_menu_open.
    let mut add_menu_owner_tag = use_hook(|| CopyValue::new((add_menu_owner.clone(), false)));
    let raw_menu_open = add_menu_open();
    let menu_open_effective = {
        let mut tag = add_menu_owner_tag.write();
        if tag.1 != raw_menu_open {
            *tag = (add_menu_owner.clone(), raw_menu_open);
        }
        raw_menu_open && tag.0 == add_menu_owner
    };
    let mut menu_signal = add_menu_open;
    let mut menu_tag = add_menu_owner_tag;
    let menu_owner = add_menu_owner.clone();
    let set_menu_open = EventHandler::new(move |next: bool| {
        menu_signal.set(next);
        menu_tag.set((menu_owner.clone(), next));
    });

    let top_slot = if let (
        Some(on_place_component),
        Some(layout_target),
        Some(parts_query),
        Some(on_browse_parts),
    ) = (
        on_place_component,
        layout_target,
        parts_query,
        on_browse_parts,
    ) {
        Some(rsx! {
            AddObjectEntry {
                menu_open: menu_open_effective,
                set_menu_open,
                show_trigger: !use_external_add_action,
                on_select,
                matrix_setup,
                matrix_inspector,
                existing_half,
                snapshot: AcceptedSource(snapshot.clone()),
                scope: active_scope.clone(),
                selected_matrix_action: selected_matrix_action.clone(),
                on_place_component,
                layout_target,
                parts_query,
                on_browse_parts,
            }
        })
    } else {
        None
    };

    let runtime_select = runtime.clone();
    let on_shared_select = use_callback(move |req: tree::TreeSelectRequest| {
        let outline_action = req.activate_outline.and_then(|activation| {
            let model = runtime_select.model();
            let snapshot = model.accepted.as_ref()?;
            if snapshot.token != activation.token
                || snapshot.document.revision != activation.revision
            {
                return None;
            }
            super::outline_lifecycle::OutlineAction::for_tree(
                snapshot,
                &req.scope,
                req.scope.scope_epoch,
                &req.context,
            )
        });
        on_select.call(TreeSelectRequest {
            scope: req.scope,
            context: req.context,
            mode: req.mode,
            outline_action,
        });
    });
    let on_row_selected = use_callback(move |(scope, context): (Scope, TreeContext)| {
        publish_layout_target(&runtime, layout_target, &scope, &context);
    });

    rsx! {
        SharedObjectsTree {
            selected_context,
            on_select: on_shared_select,
            on_navigate,
            on_nudge,
            top_slot,
            placement_error,
            hide_tree: menu_open_effective || existing_half_active,
            extra_expanded,
            on_toggle_extra: Some(on_toggle_extra),
            on_row_selected: Some(on_row_selected),
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn AddObjectEntry(
    menu_open: bool,
    set_menu_open: EventHandler<bool>,
    show_trigger: bool,
    on_select: EventHandler<TreeSelectRequest>,
    matrix_setup: Option<MatrixSetupController>,
    matrix_inspector: Option<MatrixInspectorHandle>,
    existing_half: ExistingHalfController,
    snapshot: AcceptedSource,
    scope: Option<Scope>,
    selected_matrix_action: Option<(Scope, String, String)>,
    on_place_component: EventHandler<boardstudio_web_ui_model::state::ComponentPlacementAction>,
    layout_target: Signal<Option<String>>,
    parts_query: super::parts::PartsQuery,
    on_browse_parts: EventHandler<()>,
) -> Element {
    let mut layouts_open = use_signal(|| true);
    let mut matrix_actions_open = use_signal(|| true);
    let mut geometry_open = use_signal(|| true);
    let snapshot = snapshot.0;
    let open_menu = menu_open;
    let matrix_open = matrix_setup
        .as_ref()
        .map(|mount| (mount.can_open, mount.on_open));
    let existing_half_open = (existing_half.can_open, existing_half.on_open);
    // The selected matrix's label and id, plus the scope to select first when the matrix is only named.
    let matrix_actions = matrix_inspector
        .as_ref()
        .and_then(|mount| {
            let id = mount.selected_matrix_id().filter(|_| mount.is_active())?;
            Some((format!("Matrix {id}"), id, None, mount.clone()))
        })
        .or_else(|| {
            let (scope, matrix_id, label) = selected_matrix_action?;
            Some((
                label,
                matrix_id.clone(),
                Some((scope, matrix_id)),
                matrix_inspector.clone()?,
            ))
        });
    rsx! {
            if show_trigger || open_menu {
                div { class: if show_trigger { "relative shrink-0 border-b border-border px-2.5 py-2 [&>button]:min-h-[38px] [&>button]:w-full" } else { "relative shrink-0" },
                    if show_trigger {
                        Button {
                            variant: ButtonVariant::Secondary,
                            button_type: "button",
                            id: "m1-add-object-trigger",
                            aria_label: "Add object",
                            class: "max-[760px]:min-h-control-touch!",
                            aria_expanded: open_menu,
                            onclick: move |_| set_menu_open.call(!menu_open),

                            svg {
                                class: "size-4 fill-none stroke-current stroke-[1.8] [stroke-linecap:round]",
                                "aria-hidden": "true",
                                view_box: "0 0 16 16",
                                path { d: "M8 3v10M3 8h10" }
                            }
                            "Add object"

                        }
                    }
                    if open_menu {
                        section {
                            role: "region",
                            aria_label: "Add",
                            class: "relative mt-3 grid max-h-[calc(100dvh-168px)] gap-1.5 overflow-y-auto overscroll-contain bg-card [&_h3]:mb-[5px] [&_h3]:text-xs [&_button]:min-h-9 [&_button]:w-full [&_button]:text-left [&_small]:text-muted-foreground",
                            onkeydown: move |event: KeyboardEvent| {
                                if event.key() == Key::Escape {
                                    event.prevent_default();
                                    event.stop_propagation();
                                    set_menu_open.call(false);
                                    focus_add_object();
                                }
                            },

                            Button { variant: ButtonVariant::Secondary,
    button_type: "button",
    onclick: move |_| { set_menu_open.call(false); focus_add_object(); },
                                "← Back to objects"
                             }
                            if let Some(scope) = scope.as_ref() {
                                if let Some(board) = snapshot
                                    .document
                                    .boards
                                    .iter()
                                    .find(|board| board.id == scope.board_id)
                                {
                                    strong { class: "text-muted-foreground text-sm font-medium", "Add to {board.name}" }
                                }
                            }
                            AddMenuSection {
                                heading: "Layouts".to_owned(),
                                open: layouts_open(),
                                on_open_change: move |next| layouts_open.set(next),

                                    if existing_half.visible {
                                        AddMenuEntry {
                                            label: "Mirror existing half…",
                                            hint: "Create a linked half from an existing layout",
                                            enabled: existing_half_open.0,
                                            on_press: move |_| {
                                                set_menu_open.call(false);
                                                existing_half_open.1.call(());
                                            },
                                        }
                                    }
                                    if let Some((can_open, on_open)) = matrix_open {
                                        AddMenuEntry {
                                            label: "Matrix…",
                                            hint: "Single or mirrored-pair rows, columns & key assemblies",
                                            enabled: can_open,
                                            on_press: move |_| {
                                                set_menu_open.call(false);
                                                on_open.call(());
                                            },
                                        }
                                    }
                            }
                            if let Some((matrix_label, matrix_id, selection, mount)) = matrix_actions
                            {
                                {
                                    rsx! {
                                        AddMenuSection {
                                            heading: matrix_label,
                                            open: matrix_actions_open(),
                                            on_open_change: move |next| matrix_actions_open.set(next),
                                            for (label, rows) in [("Add row", true), ("Add column", false)] {
                                                {
                                                    let selection = selection.clone();
                                                    let mount = mount.clone();
                                                    let matrix_id = matrix_id.clone();
                                                    rsx! {
                                                        AddMenuEntry {
                                                            label: label,
                                                            on_press: move |_| {
                                                                set_menu_open.call(false);
                                                                if let Some((scope, matrix_id)) = selection.clone() {
                                                                    on_select.call(TreeSelectRequest {
                                                                        scope: scope.clone(),
                                                                        context: TreeContext::Matrix { matrix_id: matrix_id.clone() },
                                                                        mode: SelectionMode::Replace,
                                                                        outline_action: None,
                                                                    });
                                                                    publish_layout_target(
                                                                        &mount.runtime.0,
                                                                        Some(layout_target),
                                                                        &scope,
                                                                        &TreeContext::Matrix { matrix_id },
                                                                    );
                                                                }
                                                                if let Err(message) = mount.grow(&matrix_id, rows) {
                                                                    mount.runtime.0.report(message);
                                                                }
                                                            },
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            section { "aria-label": "Parts",
                                super::parts::AddObjectComponentChooser {
                                    snapshot,
                                    scope: scope.clone(),
                                    layout_target,
                                    query: parts_query,
                                    on_browse: on_browse_parts,
                                    on_place: EventHandler::new(move |action| {
                                        set_menu_open.call(false);
                                        on_place_component.call(action);
                                    }),
                                }
                            }
                            if let Some(scope) = scope.as_ref() {
                                AddMenuSection {
                                    heading: "Board geometry".to_owned(),
                                    open: geometry_open(),
                                    on_open_change: move |next| geometry_open.set(next),
                                    AddMenuEntry {
                                        label: "Board outline…",
                                        on_press: {
                                            let scope = scope.clone();
                                            move |_| {
                                                set_menu_open.call(false);
                                                on_select.call(TreeSelectRequest {
                                                    scope: scope.clone(),
                                                    context: TreeContext::Outline {
                                                        board_id: scope.board_id.clone(),
                                                    },
                                                    mode: SelectionMode::Replace,
                                                    outline_action: None,
                                                });
                                            }
                                        },
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(projection) = existing_half.projection.clone() {
                ExistingHalfSetup {
                    projection,
                    on_cancel: existing_half.on_cancel,
                    on_create: existing_half.on_create,
                }
            }
        }
}

/// One Add-menu collapsible section: identical trigger/content chrome; only the
/// title, open state and entries vary.
#[cfg(target_arch = "wasm32")]
#[component]
fn AddMenuSection(
    heading: String,
    open: bool,
    on_open_change: EventHandler<bool>,
    children: Element,
) -> Element {
    rsx! {
        Collapsible {
            keep_mounted: true,
            open: Some(open),
            on_open_change: move |next| on_open_change.call(next),
            CollapsibleTrigger { class: "group min-h-control-touch w-full justify-start px-3 py-2 text-left text-sm font-semibold", "{heading}"  ChevronDown { class: "ml-auto size-4 shrink-0 transition-transform group-data-[state=open]:rotate-180" } }
            CollapsibleContent {
                hidden: !open,
                inert: (!open).then_some(""),
                {children}
            }
        }
    }
}

/// One Add-menu entry: identical Secondary button chrome; only the label, hint,
/// availability and press action vary.
#[cfg(target_arch = "wasm32")]
#[component]
fn AddMenuEntry(
    label: String,
    #[props(into, optional)] hint: Option<String>,
    #[props(default = true)] enabled: bool,
    on_press: EventHandler<()>,
) -> Element {
    rsx! {
        Item { class: "p-0",
            Button { variant: ButtonVariant::Secondary,
                button_type: "button",
                disabled: !enabled,
                onclick: move |_| on_press.call(()),
                class: "w-full justify-start whitespace-normal h-auto min-h-control",
                "{label}"
                if let Some(hint) = hint {
                    small { "{hint}" }
                }
            }
        }
    }
}

/// Keep Space activation on controls from starting canvas pan: native control
/// activation must not become the canvas's Space-pan shortcut.
#[cfg(target_arch = "wasm32")]
pub use boardstudio_web_ui_shared::keyboard::stop_space_pan;

#[cfg(target_arch = "wasm32")]
fn focus_add_object() {
    use wasm_bindgen::JsCast;
    if let Some(element) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.get_element_by_id("m1-add-object-trigger"))
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = element.focus();
    }
}

/// Branch ids a just-created mirrored pair expands.
#[cfg(target_arch = "wasm32")]
fn pair_expansion_ids(created: &MirroredPairCreated) -> [String; 4] {
    [
        format!("half:{}", created.left_layout_id),
        format!("half:{}", created.right_layout_id),
        format!("matrix:{}", created.left_matrix_id),
        format!("matrix:{}", created.right_matrix_id),
    ]
}

/// Publish the selected matrix's placement layout after a tree selection the
/// user just made. Guarded like the selection handler (current session scope
/// plus current context) so a stale row never publishes; runs in event
/// callbacks, never during render.
#[cfg(target_arch = "wasm32")]
pub fn publish_layout_target(
    runtime: &Runtime,
    layout_target: Option<Signal<Option<String>>>,
    scope: &Scope,
    context: &TreeContext,
) {
    let Some(mut target) = layout_target else {
        return;
    };
    if runtime.scope().as_ref() != Some(scope) {
        return;
    }
    let model = runtime.model();
    if !super::selection::context_is_current(&model, scope, context) {
        return;
    }
    let next = matrix_id_for_context(context).and_then(|matrix_id| {
        model.accepted.as_ref().and_then(|snapshot| {
            mirror_links::layout_for_matrix(
                &snapshot.document.layouts,
                &model.active_board_id,
                matrix_id,
            )
            .map(|layout| layout.id.clone())
        })
    });
    if *target.peek() != next {
        target.set(next);
    }
}

#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_model::tree::AcceptedSource;
