#[cfg(target_arch = "wasm32")]
use crate::runtime::Runtime;
#[cfg(target_arch = "wasm32")]
use boardstudio_application::{ReadModel, Scope, SelectionMode, SessionEpoch};
#[cfg(target_arch = "wasm32")]
use boardstudio_web_layout_core::mirror_links;
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_model::Workspace;
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_shared::ui::alert::{Alert, AlertDescription, AlertVariant};
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_shared::ui::toggle_group::{ToggleGroup, ToggleItem};
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_shared::ui::{
    collapsible::{Collapsible, CollapsibleContent, CollapsibleTrigger},
    item::Item,
};
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_shared::ui::{
    icons::ChevronDown,
    tooltip::{Tooltip, TooltipContent, TooltipTrigger},
};

#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_shared::inspector_fields::SelectField;
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_shared::ui::button::{Button, ButtonSize, ButtonVariant};
#[cfg(target_arch = "wasm32")]
use dioxus::prelude::*;
#[cfg(target_arch = "wasm32")]
use existing_half::use_existing_half;
#[cfg(target_arch = "wasm32")]
use std::{collections::BTreeSet, rc::Rc};

#[cfg(target_arch = "wasm32")]
mod add_matrix_surface;
#[cfg(target_arch = "wasm32")]
mod board_setup_controller;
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
#[cfg(target_arch = "wasm32")]
pub use board_setup_controller::{BoardSetupMount, use_board_setup};
pub use boardstudio_web_layout_core::layout_rail_tool::transform_tools;
pub use boardstudio_web_layout_core::layout_selection_kind::LayoutSelectionKind;
use boardstudio_web_ui_model::tree;
#[cfg(target_arch = "wasm32")]
pub use existing_half::{ExistingHalfMount, ExistingHalfSetup};
#[cfg(target_arch = "wasm32")]
pub use keycap_size::{KeySizeControls, KeySizeMount, use_key_size};
#[cfg(target_arch = "wasm32")]
pub use layout_align::{AlignCommand, AlignReference, LayoutAlignMount, use_canvas_align};
#[cfg(target_arch = "wasm32")]
pub use layout_anchor_pick::{AnchorPickOwner, LayoutAnchorPickOverlay};
#[cfg(target_arch = "wasm32")]
pub use layout_rail::{
    LayoutRailOverlay, LayoutTransformRuntime, LayoutTransformTool, RailTarget, ToolActivation,
    activate_transform_tool,
};
#[cfg(target_arch = "wasm32")]
pub use layout_rail_menu::{
    LayoutContextActionToolbar, LayoutTransformMenuMount, LayoutTransformToolbar,
};
#[cfg(target_arch = "wasm32")]
pub use layout_toolbar::{
    GestureSnapInputs, LayoutCanvasGridStyle, LayoutCommandMenu, LayoutCommandPill, LayoutSnapDock,
    LayoutSnapIntent, LayoutSnapSettings, TreeCellAnchor, context_for_selection_kind,
    gesture_snap_inputs, layout_canvas_grid_style, snap_label as layout_snap_label,
};
#[cfg(target_arch = "wasm32")]
pub use matrix_inspector::{MatrixInspector, MatrixInspectorMount, use_matrix_inspector};
#[cfg(target_arch = "wasm32")]
pub use matrix_preset::{
    MatrixPreset, SwitchOrientation as MatrixSwitchOrientation, matrix_with_preset,
};
#[cfg(target_arch = "wasm32")]
pub use matrix_setup::{
    MatrixPlacementInput, MatrixPlacementMove, MatrixPlacementSession, MatrixPlacementSource,
    MatrixSetup, MatrixSetupMount, use_matrix_placement,
};
#[cfg(target_arch = "wasm32")]
pub use matrix_setup_controller::use_matrix_setup;
#[cfg(target_arch = "wasm32")]
pub use matrix_transform::{
    DepartureControl, MatrixTransformInspector, MatrixTransformInspectorMount,
    MatrixTransformInspectorOwner, MatrixTransformProjection, SelectionDeleteControl,
    use_workspace_matrix_transform,
};
#[cfg(target_arch = "wasm32")]
pub use mirrored_pair::{
    MirroredPairCanvasOverlay, MirroredPairCreated, MirroredPairMove, MirroredPairSession,
    use_mirrored_pair,
};
#[cfg(target_arch = "wasm32")]
use tree::TreeKind;
#[cfg(all(not(target_arch = "wasm32"), test))]
pub use tree::resolve_selection;
pub use tree::{ScopedTreeContext, TreeContext};

#[cfg(all(not(target_arch = "wasm32"), test))]
mod test_fixtures {
    use crate::runtime::Runtime;
    use boardstudio_core::model::{Board, ProjectDoc};
    pub use boardstudio_web_catalogue::matrix_setup_operation::test_catalogue::catalogue;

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
    pub fn open_board_document(runtime: &Runtime, id: &str, revision: u64, with_instance: bool) {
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeNudgeRequest {
    pub scope: Scope,
    pub part_id: String,
    pub dx: i8,
    pub dy: i8,
    pub large_step: bool,
}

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
    board_setup: Option<BoardSetupMount>,
    matrix_setup: Option<MatrixSetupMount>,
    pair_created: Option<Signal<Option<MirroredPairCreated>>>,
    on_place_component: Option<
        EventHandler<boardstudio_web_ui_model::state::ComponentPlacementAction>,
    >,
    layout_target: Option<Signal<Option<String>>>,
    parts_query: Option<super::parts::PartsQuery>,
    on_browse_parts: Option<EventHandler<()>>,
    placement_error: Option<String>,
    matrix_inspector: Option<MatrixInspectorMount>,
    add_object_menu_open: Option<Signal<bool>>,
) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let workspace = use_context::<super::WorkspaceState>().0;
    let case_workspace = workspace() == Workspace::Case;
    let pcb_workspace = workspace() == Workspace::Pcb;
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
    let raw = boardstudio_web_ui_model::store::PtrArc(snapshot.document.clone());
    let resolved = use_memo(use_reactive((&raw,), move |(raw,)| {
        store
            .and_then(|store| (store.resolved_document)())
            .unwrap_or_else(|| match boardstudio_application::resolved_document(&raw) {
                std::borrow::Cow::Borrowed(_) => raw,
                std::borrow::Cow::Owned(document) => std::sync::Arc::new(document).into(),
            })
    }))();
    let document = &*resolved;
    let board_id = model.active_board_id.clone();
    let active_scope = runtime.scope();
    let instance_scope = active_scope.clone();
    let navigate_instance = on_navigate;
    let mut defaults = tree::default_disclosures(document, &board_id);
    defaults.extend(
        [
            "Switches",
            "MCUs",
            "Diodes",
            "LEDs",
            "Encoders",
            "Connectors",
            "Other",
        ]
        .map(|name| format!("category:{name}")),
    );
    let disclosure_scope: DisclosureScope = (
        snapshot.session_epoch,
        document.id.clone(),
        board_id.clone(),
    );
    let expanded = use_signal(|| (disclosure_scope.clone(), defaults.clone()));
    let created_pair = pair_created();
    let expansion = Rc::new(ExpansionInputs {
        scope: disclosure_scope.clone(),
        defaults: defaults.clone(),
        created: created_pair.clone(),
    });
    let current_expanded = expanded_for_render(&expanded.read(), &expansion);
    let instances: Vec<_> = document
        .hardware
        .as_ref()
        .map(|hardware| {
            hardware
                .instances
                .iter()
                .filter(|instance| instance.board_id == board_id)
                .collect()
        })
        .unwrap_or_default();
    let active_instance = model.active_instance_id.clone().unwrap_or_default();
    let mut by_part = use_signal(stored_object_view);
    let source = AcceptedSource(snapshot.clone());
    let grouping_choice = use_memo(move || if by_part() { "part" } else { "layout" }.to_owned());
    let group_by_part = by_part();
    let items = use_memo(use_reactive(
        (
            &source,
            &resolved,
            &board_id,
            &current_expanded,
            &group_by_part,
        ),
        |(source, resolved, board_id, expanded, by_part)| {
            let snapshot = &source.0;
            let document = &*resolved;
            let mut items = if by_part {
                grouped_part_tree(
                    &ReadModel {
                        accepted: Some(snapshot.clone()),
                        active_board_id: board_id.clone(),
                        ..ReadModel::default()
                    },
                    &expanded,
                )
            } else {
                tree::build_tree(
                    document,
                    &board_id,
                    tree::Grouping::Column,
                    &expanded,
                    &snapshot.scene.matrix_scenes,
                    &snapshot.scene.board_outline_scenes,
                )
            };
            for board in document.boards.iter().filter(|board| board.id != board_id) {
                items.push(tree::TreeItem {
                    id: format!("board:{}", board.id),
                    label: board.name.clone(),
                    detail: Some(format!("{} parts", board.part_ids.len())),
                    level: 0,
                    kind: TreeKind::Board,
                    context: Some(TreeContext::Board {
                        board_id: board.id.clone(),
                    }),
                    expanded: None,
                    primary_id: None,
                    expandable: false,
                });
            }
            items
        },
    ));
    let items = items.read();

    let current_context = selected_context.read().clone().filter(|selected| {
        active_scope.as_ref() == Some(&selected.scope)
            && super::selection::context_is_current(&model, &selected.scope, &selected.context)
    });
    let selected_matrix_id = current_context
        .as_ref()
        .and_then(|selected| matrix_id_for_context(&selected.context));
    let selected_matrix_action = current_context.as_ref().and_then(|selected| {
        let matrix_id = selected_matrix_id?;
        let matrix = document
            .matrices
            .iter()
            .find(|matrix| matrix.id == matrix_id)?;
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
    let board_name = document
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .map_or("Board", |board| board.name.as_str());
    let pcb_title = current_context
        .as_ref()
        .and_then(|selected| tree::context_label(&model, &selected.context))
        .unwrap_or_else(|| board_name.to_owned());
    let selection_count = model.selected_part_ids.len();
    rsx! {
                aside { class: "relative flex min-h-0 min-w-0 flex-1 flex-col bg-card [&>header]:hidden", "aria-label": "Objects",
                    onkeydown: stop_space_pan,
                    header {
                        h2 { "Objects" }
                    }
                    if let Some(on_place_component) = on_place_component
                        && let Some(layout_target) = layout_target && let Some(parts_query) = parts_query
                        && let Some(on_browse_parts) = on_browse_parts
                    {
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
                    }
                    if let Some(error) = placement_error {
                        Alert {
        variant: AlertVariant::Destructive,AlertDescription {  "{error}"  } }
                    }
                    if !menu_open_effective && !existing_half_active {
                        SelectField {
                            label: "Group".to_owned(),
                            value: grouping_choice(),
                            options: vec![
                                ("layout".to_owned(), "By layout".to_owned()),
                                ("part".to_owned(), "By part".to_owned()),
                            ],
                            aria_label: "Group objects by",
                            on_commit: move |choice: String| {
                                let next = choice == "part";
                                by_part.set(next);
                                store_object_view(next);
                            },
                        }
                        div { class: "grid gap-[7px] border-b border-border px-2.5 py-[9px] empty:hidden",
                            if !pcb_workspace && !instances.is_empty() && case_workspace {
                                div {
                                    class: "grid gap-1 text-muted-foreground text-xs",
                                    role: "group",
                                    "aria-label": "Physical instance",
                                    span { "Physical instance" }
                                    div { class: "flex flex-wrap gap-1 [&_button]:min-h-11 [&_button]:text-left [&_button]:break-words",
                                        for instance in &instances {
                                            {
                                                let id = instance.id.clone();
                                                let navigation_id = id.clone();
                                                let scope = instance_scope.clone();
                                                let selected = id == active_instance;
                                                rsx! {
                                                    ToggleGroup {
                                                        aria_label: format!("{} selection", instance.name),
                                                        pressed: Some(
                                                            if selected {
                                                                std::collections::HashSet::from([0usize])
                                                            } else {
                                                                std::collections::HashSet::new()
                                                            },
                                                        ),
                                                        on_pressed_change: move |_| {
                                                            if let Some(scope) = scope.clone() {
                                                                navigate_instance
                                                                    .call((scope.clone(), scope.board_id, Some(navigation_id.clone())));
                                                            }
                                                        },
                                                        ToggleItem { index: 0usize, key: "{id}", "{instance.name}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "flex min-h-0 flex-1 flex-col",
                            div {
                                role: "tree",
                                "aria-label": "CAD structure",
                                class: "grid min-h-0 flex-1 content-start gap-0 overflow-auto overscroll-contain px-0 py-1",
                                for item in items.iter().cloned() {
                                    {
                                        let selected = item
                                            .context
                                            .as_ref()
                                            .is_some_and(|context| {
                                                current_context
                                                    .as_ref()
                                                    .is_some_and(|current| current.context == *context)
                                            });
                                        let tree_item_id = format!("m1-object-tree-{}", item.id);
                                        let toggle_item = item.clone();
                                        let select_item = item.clone();
                                        let keyboard_item = item.clone();
                                        let expansion_toggle = expansion.clone();
                                        let expansion_click = expansion.clone();
                                        let expansion_key = expansion.clone();
                                        let runtime_click = runtime.clone();
                                        let runtime_key = runtime.clone();
                                        let disclosure_label = format!(
                                            "{} {}",
                                            if item.expanded == Some(true) { "Collapse" } else { "Expand" },
                                            item.label,
                                        );
                                        let disclosure_id = format!("{tree_item_id}-disclosure");
                                        let tooltip_label = disclosure_label.clone();
                                        let is_expanded = item.expanded == Some(true);
                                        let nudge_on_key = on_nudge;
                                        let click_scope = active_scope.clone();
                                        let key_scope = active_scope.clone();
                                        let outline_action = active_scope
                                            .as_ref()
                                            .zip(item.context.as_ref())
                                            .and_then(|(scope, context)| super::outline_lifecycle::OutlineAction::for_tree(
                                                snapshot,
                                                scope,
                                                scope.scope_epoch,
                                                context,
                                            ));
                                        let click_outline_action = outline_action.clone();
                                        let key_outline_action = outline_action;
                                        rsx! {
                                            div {
                                                key: "{item.id}",
                                                class: "flex min-h-10 min-w-0 items-center gap-0.5 pr-2",
                                                style: "padding-left: {8 + item.level * 14}px",
                                                role: "treeitem",
                                                "aria-labelledby": "{tree_item_id}",
                                                "aria-level": "{item.level + 1}",
                                                "aria-selected": "{selected}",
                                                "aria-expanded": if item.expandable { "{item.expanded == Some(true)}" },
                                                if item.expandable {
                                                    Tooltip {
                                                        TooltipTrigger {
                                                            r#as: move |attributes: Vec<Attribute>| {
                                                                let toggle_item = toggle_item.clone();
                                                                let expansion = expansion_toggle.clone();
                                                                rsx! {
                                                                    Button {
                                                                        attributes,
                                                                        variant: ButtonVariant::Ghost,
                                                                        id: disclosure_id.clone(),
                                                                        class: "min-h-11 min-w-11",
                                                                        aria_label: disclosure_label.clone(),
                                                                        aria_expanded: is_expanded,
                                                                        onclick: move |_| toggle_tree(expanded, pair_created, &expansion, &toggle_item.id),
                                                                        size: ButtonSize::IconSm,
                                                                        ChevronDown { class: if is_expanded { "size-4" } else { "size-4 -rotate-90" } }
                                                                    }
                                                                }
                                                            },
                                                        }
                                                        TooltipContent { "{tooltip_label}" }
                                                    }
                                                } else {
                                                    span { class: "grid h-6 min-h-6 w-5 shrink-0 place-items-center border-0 bg-transparent p-0 text-muted-foreground", "aria-hidden": "true" }

                                                }
                                                Button { variant: ButtonVariant::Secondary,
    id: "{tree_item_id}",
    class: if selected { "flex min-h-8 min-w-0 flex-1 items-center justify-start gap-[9px] rounded-[3px] border-primary bg-selected px-[5px] text-left text-selected-foreground [&_span]:text-selected-foreground" } else { "flex min-h-8 min-w-0 flex-1 items-center justify-start gap-[9px] rounded-[3px] border-transparent bg-transparent px-[5px] text-left hover:bg-accent" },
    onclick: move |_| {
                                                    let toggle = ExpansionToggle { expanded, pair_created, inputs: &expansion_click };
                                                    activate_tree_row(&select_item, click_scope.clone(), click_outline_action.clone(), on_select, on_navigate, toggle);
                                                    if let (Some(scope), Some(context)) = (click_scope.clone(), select_item.context.clone()) {
                                                        publish_layout_target(&runtime_click, layout_target, &scope, &context);
                                                    }
                                                },
    onkeydown: move |event: KeyboardEvent| {
                                                    let key = event.data().key().to_string();
                                                    if key == "Enter" || key == " " {
                                                        event.prevent_default();
                                                        let toggle = ExpansionToggle { expanded, pair_created, inputs: &expansion_key };
                                                        activate_tree_row(&keyboard_item, key_scope.clone(), key_outline_action.clone(), on_select, on_navigate, toggle);
                                                        if let (Some(scope), Some(context)) = (key_scope.clone(), keyboard_item.context.clone()) {
                                                            publish_layout_target(&runtime_key, layout_target, &scope, &context);
                                                        }
                                                    } else if let Some((dx, dy)) = match key.as_str() {
                                                        "ArrowLeft" => Some((-1, 0)),
                                                        "ArrowRight" => Some((1, 0)),
                                                        "ArrowUp" => Some((0, 1)),
                                                        "ArrowDown" => Some((0, -1)),
                                                        _ => None,
                                                    } {
                                                        let standalone = matches!(
                                                            keyboard_item.context.as_ref(),
                                                            Some(TreeContext::Component {
                                                                matrix_id: None,
                                                                ..
                                                            })
                                                        );
                                                        if (keyboard_item.kind == TreeKind::Key || standalone)
                                                            && let Some(part_id) = keyboard_item.primary_id.clone()
                                                            && let Some(scope) = key_scope.clone()
                                                        {
                                                            event.prevent_default();
                                                            nudge_on_key.call(TreeNudgeRequest {
                                                                scope,
                                                                part_id,
                                                                dx,
                                                                dy,
                                                                large_step: event.data().modifiers().shift(),
                                                            });
                                                        }
                                                    }
                                                },

                                                    span { class: "block size-[17px] shrink-0 text-muted-foreground [&_svg]:block [&_svg]:size-[17px]", {tree_glyph(item.kind)} }
                                                    span { class: if pcb_workspace { "min-w-0 shrink-0 overflow-visible text-sm font-[650] leading-normal text-foreground" } else { "min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-sm leading-normal text-foreground" },
                                                        "{item.label}"
                                                    }
                                                    if let Some(detail) = item.detail {
                                                        span { class: "ml-auto min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-xs text-muted-foreground", "{detail}" }
                                                    }

                                                 }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if pcb_workspace {
                            footer { class: "flex shrink-0 flex-col gap-[5px] border-t border-border px-5 py-4 text-xs [&_span]:text-muted-foreground",
                                strong { "{pcb_title}" }
                                span { "{board_name} / PCB" }
                                span {
                                    if selection_count > 0 {
                                        "{selection_count} selected"
                                    } else {
                                        "Select an object to edit"
                                    }
                                }
                            }
                        }
                    }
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
    matrix_setup: Option<MatrixSetupMount>,
    matrix_inspector: Option<MatrixInspectorMount>,
    existing_half: ExistingHalfMount,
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

/// Identity of the document + board a stored tree expansion belongs to.
#[cfg(target_arch = "wasm32")]
type DisclosureScope = (SessionEpoch, String, String);

/// Stored tree expansion: the scope it was captured for plus the expanded ids.
#[cfg(target_arch = "wasm32")]
type StoredExpansion = (DisclosureScope, BTreeSet<String>);

/// Owned snapshot of everything toggle callbacks need to recompute the
/// effective expansion. Shared per render via Rc so closures stay 'static.
#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
struct ExpansionInputs {
    scope: DisclosureScope,
    defaults: BTreeSet<String>,
    created: Option<MirroredPairCreated>,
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

/// A created pair only expands branches in its own document + board.
#[cfg(target_arch = "wasm32")]
fn pair_in_scope(created: &MirroredPairCreated, scope: &DisclosureScope) -> bool {
    created.scope.session_epoch == scope.0
        && created.scope.document_id == scope.1
        && created.scope.board_id == scope.2
}

/// Everything a tree toggle needs: the stored expansion, the one-shot pair
/// notification, and the inputs to recompute the effective set.
#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
struct ExpansionToggle<'a> {
    expanded: Signal<StoredExpansion>,
    pair_created: Signal<Option<MirroredPairCreated>>,
    inputs: &'a ExpansionInputs,
}

/// Purely derive the effective expansion: fresh defaults every render, plus
/// the stored toggles when they belong to this scope, plus a just-created
/// pair's branches. Zero signal writes during render.
#[cfg(target_arch = "wasm32")]
fn expanded_for_render(stored: &StoredExpansion, inputs: &ExpansionInputs) -> BTreeSet<String> {
    let mut current = inputs.defaults.clone();
    if stored.0 == inputs.scope {
        current.extend(stored.1.iter().cloned());
    }
    if let Some(created) = inputs.created.as_ref()
        && pair_in_scope(created, &inputs.scope)
    {
        current.extend(pair_expansion_ids(created));
    }
    current
}

/// The stored Objects grouping.
#[cfg(target_arch = "wasm32")]
fn stored_object_view() -> bool {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item("boardstudio:v2:object-view").ok().flatten())
        .as_deref()
        == Some("part")
}

#[cfg(target_arch = "wasm32")]
fn store_object_view(by_part: bool) {
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = storage.set_item(
            "boardstudio:v2:object-view",
            if by_part { "part" } else { "layout" },
        );
    }
}

#[cfg(target_arch = "wasm32")]
fn toggle_tree(
    mut expanded: Signal<StoredExpansion>,
    mut pair_created: Signal<Option<MirroredPairCreated>>,
    inputs: &ExpansionInputs,
    id: &str,
) {
    let mut current = expanded_for_render(&expanded.peek(), inputs);
    if !current.remove(id) {
        current.insert(id.to_owned());
    }
    expanded.set((inputs.scope.clone(), current));
    // Fold the created pair's branches into the stored set, then consume the
    // one-shot notification so a later toggle-off sticks.
    if inputs
        .created
        .as_ref()
        .is_some_and(|created| pair_in_scope(created, &inputs.scope))
        && pair_created.peek().is_some()
    {
        pair_created.set(None);
    }
}

/// Activate a tree row from click or keyboard: navigate to a foreign board,
/// otherwise select, then expand a collapsed board row.
#[cfg(target_arch = "wasm32")]
fn activate_tree_row(
    item: &tree::TreeItem,
    scope: Option<Scope>,
    outline_action: Option<super::outline_lifecycle::OutlineAction>,
    on_select: EventHandler<TreeSelectRequest>,
    on_navigate: EventHandler<(Scope, String, Option<String>)>,
    toggle: ExpansionToggle<'_>,
) {
    if let Some(context) = item.context.clone() {
        if let Some(scope) = scope {
            if let TreeContext::Board { board_id } = &context
                && *board_id != scope.board_id
            {
                on_navigate.call((scope, board_id.clone(), None));
                return;
            }
            on_select.call(TreeSelectRequest {
                scope,
                context,
                mode: SelectionMode::Replace,
                outline_action,
            });
        }
        if item.kind == TreeKind::Board && item.expanded != Some(true) {
            toggle_tree(
                toggle.expanded,
                toggle.pair_created,
                toggle.inputs,
                &item.id,
            );
        }
    } else if item.expandable {
        toggle_tree(
            toggle.expanded,
            toggle.pair_created,
            toggle.inputs,
            &item.id,
        );
    }
}

/// Publish the selected matrix's placement layout after a tree selection the
/// user just made. Guarded like the selection handler (current session scope
/// plus current context) so a stale row never publishes; runs in event
/// callbacks, never during render.
#[cfg(target_arch = "wasm32")]
fn publish_layout_target(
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
fn tree_glyph(kind: TreeKind) -> Element {
    rsx! {
        svg {
            view_box: "0 0 16 16",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.3",
            "aria-hidden": "true",
            if kind == TreeKind::Matrix {
                rect {
                    x: "2",
                    y: "2",
                    width: "12",
                    height: "12",
                    rx: "1",
                }
                path { d: "M6 2v12M10 2v12M2 6h12M2 10h12" }
            } else if kind == TreeKind::Row {
                path { d: "M2 4h12M2 8h12M2 12h12" }
            } else if kind == TreeKind::Column {
                path { d: "M8 2v12M5 5l3-3 3 3M5 11l3 3 3-3" }
            } else if kind == TreeKind::Key {
                rect {
                    x: "2",
                    y: "2",
                    width: "12",
                    height: "12",
                    rx: "2",
                }
            } else if kind == TreeKind::Component {
                path { d: "m8 1.8 6.2 6.2L8 14.2 1.8 8z" }
                circle { cx: "8", cy: "8", r: "1.4" }
            } else if kind == TreeKind::Components {
                rect {
                    x: "2",
                    y: "2",
                    width: "8",
                    height: "8",
                    rx: "1",
                }
                rect {
                    x: "6",
                    y: "6",
                    width: "8",
                    height: "8",
                    rx: "1",
                }
                path { d: "M4 4h4M8 8h4" }
            } else if kind == TreeKind::Outline || kind == TreeKind::OutlineVersion {
                path { d: "M3 3h10v10H3zM6 6h4M6 9h4" }
            } else if kind == TreeKind::Bridge {
                path { d: "M2 12c2-7 4-7 6 0s4 7 6 0" }
            } else {
                path { d: "M2 2h8v3h4v9H2z" }
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
use boardstudio_web_layout_core::tree_projection_logic::AcceptedSource;
#[cfg(target_arch = "wasm32")]
pub(crate) use boardstudio_web_layout_core::tree_projection_logic::grouped_part_tree;
