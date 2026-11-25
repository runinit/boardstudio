//! Shared Objects tree and board-add action used by PCB, Keycaps, and Layout.
//!
//! Layout-only forms (matrix setup, existing half, add-object popover) stay in
//! `boardstudio-web-layout` and can pass their optional header/alert elements
//! into this shared tree.
use crate::inspector_fields::SelectField;
use crate::keyboard::stop_space_pan;
use crate::runtime::Runtime;
use crate::ui::{
    alert::{Alert, AlertDescription, AlertVariant},
    button::{Button, ButtonSize, ButtonVariant},
    icons::ChevronDown,
    toggle_group::{ToggleGroup, ToggleItem},
    tooltip::{Tooltip, TooltipContent, TooltipTrigger},
};
use boardstudio_application::{
    AcceptedSnapshot, Durability, EditResolver, Lifecycle, ReadModel, Resolution, Scope,
    SelectionMode, SessionEpoch, SnapshotToken,
};
use boardstudio_model::model::{
    Board, CornerStyle, EditOperation, Operation, OutlineFeature, OutlineSettings,
};
use boardstudio_web_ui_model::{
    Workspace, selection,
    state::WorkspaceState,
    tree::{
        self, AcceptedSource, OutlineVersionActivation, ScopedTreeContext, TreeContext, TreeItem,
        TreeKind, TreeNudgeRequest, TreeSelectRequest, grouped_part_tree,
    },
};
use dioxus::prelude::*;
use std::{collections::BTreeSet, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardCreateOwner {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
    pub generation: u64,
    pub workspace: Workspace,
}

fn reference_outline_settings() -> OutlineSettings {
    OutlineSettings {
        corners: CornerStyle::Fillet,
        size: 2.0,
        bridge_width: 10.0,
        repair: None,
    }
}

fn add_board_resolver(board_id: String, outline_id: String) -> EditResolver {
    EditResolver::new("layout-add-board", move |accepted: &AcceptedSnapshot| {
        let document = &accepted.document;
        if document.boards.iter().any(|board| board.id == board_id)
            || document
                .outline
                .iter()
                .any(|feature| feature.id() == outline_id)
        {
            return Resolution::Retire("The new board identity is already in use.".into());
        }
        let mut replacement = document.as_ref().clone();
        replacement.boards.push(Board {
            id: board_id.clone(),
            name: format!("Board {}", replacement.boards.len() + 1),
            outline_ids: vec![outline_id.clone()],
            part_ids: Vec::new(),
            net_ids: Vec::new(),
            thickness: 1.6,
            traces: Vec::new(),
            vias: Vec::new(),
        });
        replacement.outline.push(OutlineFeature::PartEnvelope {
            id: outline_id.clone(),
            settings: reference_outline_settings(),
            connections: Vec::new(),
            part_ids: Vec::new(),
            margin: 4.0,
            operation: Operation::Add,
        });
        Resolution::submit(
            vec![board_id.clone(), outline_id.clone()],
            EditOperation::ReplaceDocument {
                document: Box::new(replacement),
            },
        )
    })
}

fn board_source(runtime: &Runtime, workspace: Workspace) -> Option<BoardCreateOwner> {
    if !matches!(
        workspace,
        Workspace::Layout | Workspace::Pcb | Workspace::Keymap | Workspace::Keycaps
    ) {
        return None;
    }
    let model = runtime.model();
    let snapshot = model.accepted.as_ref()?;
    let scope = runtime.scope()?;
    let durability_ready = matches!(
        model.durability,
        Durability::Saved { revision } | Durability::Saving { revision }
            if revision == snapshot.document.revision
    );
    if model.lifecycle != Lifecycle::Ready
        || !durability_ready
        || model.gesture.is_some()
        || model.display_preview.is_some()
        || snapshot.session_epoch != scope.session_epoch
        || snapshot.document.id != scope.document_id
        || !snapshot
            .document
            .boards
            .iter()
            .any(|board| board.id == scope.board_id)
    {
        return None;
    }
    Some(BoardCreateOwner {
        generation: scope.scope_epoch,
        scope,
        token: snapshot.token,
        revision: snapshot.document.revision,
        workspace,
    })
}

/// Direct board-add action replacing `BoardSetupMount`.
pub fn use_board_add_action(
    runtime: Rc<Runtime>,
    workspace: Signal<Workspace>,
    on_navigate: EventHandler<(Scope, String, Option<String>)>,
) -> (Option<BoardCreateOwner>, EventHandler<BoardCreateOwner>) {
    let owner = board_source(&runtime, workspace());
    let on_add = use_callback({
        let runtime = runtime.clone();
        move |owner: BoardCreateOwner| {
            if board_source(&runtime, workspace()).as_ref() != Some(&owner) {
                return;
            }
            let model = runtime.model();
            let Some(snapshot) = model.accepted.as_ref() else {
                return;
            };
            let operation = runtime.operation();
            let mut suffix = operation.0;
            let (board_id, outline_id) = loop {
                let board_id = format!("board-{suffix}");
                let outline_id = format!("board-outline-{suffix}");
                if !snapshot
                    .document
                    .boards
                    .iter()
                    .any(|board| board.id == board_id)
                    && !snapshot
                        .document
                        .outline
                        .iter()
                        .any(|feature| feature.id() == outline_id)
                {
                    break (board_id, outline_id);
                }
                let Some(next) = suffix.checked_add(1) else {
                    return;
                };
                suffix = next;
            };
            if let Ok(snapshot) = runtime.commit(
                "layout-add-board",
                add_board_resolver(board_id.clone(), outline_id),
            ) && snapshot
                .document
                .boards
                .iter()
                .any(|board| board.id == board_id)
            {
                on_navigate.call((owner.scope.clone(), board_id, None));
            }
        }
    });
    (owner, on_add)
}

pub fn stored_object_view() -> bool {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item("boardstudio:v2:object-view").ok().flatten())
        .as_deref()
        == Some("part")
}

pub fn store_object_view(by_part: bool) {
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = storage.set_item(
            "boardstudio:v2:object-view",
            if by_part { "part" } else { "layout" },
        );
    }
}

pub fn tree_glyph(kind: TreeKind) -> Element {
    rsx! {
        svg {
            view_box: "0 0 16 16",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.3",
            "aria-hidden": "true",
            if kind == TreeKind::Matrix {
                rect { x: "2", y: "2", width: "12", height: "12", rx: "1" }
                path { d: "M6 2v12M10 2v12M2 6h12M2 10h12" }
            } else if kind == TreeKind::Row {
                path { d: "M2 4h12M2 8h12M2 12h12" }
            } else if kind == TreeKind::Column {
                path { d: "M8 2v12M5 5l3-3 3 3M5 11l3 3 3-3" }
            } else if kind == TreeKind::Key {
                rect { x: "2", y: "2", width: "12", height: "12", rx: "2" }
            } else if kind == TreeKind::Component {
                path { d: "m8 1.8 6.2 6.2L8 14.2 1.8 8z" }
                circle { cx: "8", cy: "8", r: "1.4" }
            } else if kind == TreeKind::Components {
                rect { x: "2", y: "2", width: "8", height: "8", rx: "1" }
                rect { x: "6", y: "6", width: "8", height: "8", rx: "1" }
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

type DisclosureScope = (SessionEpoch, String, String);
type StoredExpansion = (DisclosureScope, BTreeSet<String>);

fn expanded_for_render(
    stored: &StoredExpansion,
    scope: &DisclosureScope,
    defaults: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut current = defaults.clone();
    if &stored.0 == scope {
        current.extend(stored.1.iter().cloned());
    }
    current
}

fn toggle_tree(
    mut expanded: Signal<StoredExpansion>,
    scope: &DisclosureScope,
    defaults: &BTreeSet<String>,
    id: &str,
) {
    let mut current = expanded_for_render(&expanded.peek(), scope, defaults);
    if !current.remove(id) {
        current.insert(id.to_owned());
    }
    expanded.set((scope.clone(), current));
}

#[derive(Clone, Copy)]
struct RowHandlers {
    on_select: EventHandler<TreeSelectRequest>,
    on_navigate: EventHandler<(Scope, String, Option<String>)>,
    expanded: Signal<StoredExpansion>,
}

fn activate_row(
    item: &TreeItem,
    scope: Option<Scope>,
    activate_outline: Option<OutlineVersionActivation>,
    handlers: RowHandlers,
    disclosure_scope: &DisclosureScope,
    defaults: &BTreeSet<String>,
) {
    if let Some(context) = item.context.clone() {
        if let Some(scope) = scope {
            if let TreeContext::Board { board_id } = &context
                && *board_id != scope.board_id
            {
                handlers.on_navigate.call((scope, board_id.clone(), None));
                return;
            }
            handlers.on_select.call(TreeSelectRequest {
                scope,
                context,
                mode: SelectionMode::Replace,
                activate_outline,
            });
        }
        if item.kind == TreeKind::Board && item.expanded != Some(true) {
            toggle_tree(handlers.expanded, disclosure_scope, defaults, &item.id);
        }
    } else if item.expandable {
        toggle_tree(handlers.expanded, disclosure_scope, defaults, &item.id);
    }
}

/// Shared read/select/nudge/board-add Objects tree for Keycaps and PCB.
#[component]
pub fn SharedObjectsTree(
    selected_context: Signal<Option<ScopedTreeContext>>,
    on_select: EventHandler<TreeSelectRequest>,
    on_navigate: EventHandler<(Scope, String, Option<String>)>,
    on_nudge: EventHandler<TreeNudgeRequest>,
    #[props(default)] top_slot: Option<Element>,
    #[props(default)] placement_error: Option<String>,
    #[props(default)] hide_tree: bool,
) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let workspace = use_context::<WorkspaceState>().0;
    let case_workspace = workspace() == Workspace::Case;
    let pcb_workspace = workspace() == Workspace::Pcb;
    let store = boardstudio_web_ui_model::try_use_app_store();
    if let Some(store) = store {
        let _ = store.scope.read();
        let _ = store.selection.read();
        let _ = store.scene.read();
        let _ = store.snapshot_meta.read();
    }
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
    let current_expanded = expanded_for_render(&expanded.read(), &disclosure_scope, &defaults);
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
                items.push(TreeItem {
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
            && selection::context_is_current(&model, &selected.scope, &selected.context)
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
    let disclosure_scope_rc = Rc::new(disclosure_scope);
    let defaults_rc = Rc::new(defaults);
    rsx! {
        aside { class: "relative flex min-h-0 min-w-0 flex-1 flex-col bg-card [&>header]:hidden", "aria-label": "Objects",
            onkeydown: stop_space_pan,
            header { h2 { "Objects" } }
            if let Some(top) = top_slot { {top} }
            if let Some(error) = placement_error {
                Alert { variant: AlertVariant::Destructive, AlertDescription { "{error}" } }
            }
            if !hide_tree {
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
                                                pressed: Some(if selected { std::collections::HashSet::from([0usize]) } else { std::collections::HashSet::new() }),
                                                on_pressed_change: move |_| {
                                                    if let Some(scope) = scope.clone() {
                                                        navigate_instance.call((scope.clone(), scope.board_id, Some(navigation_id.clone())));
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
                                let selected = item.context.as_ref().is_some_and(|context| {
                                    current_context.as_ref().is_some_and(|current| current.context == *context)
                                });
                                let tree_item_id = format!("m1-object-tree-{}", item.id);
                                let toggle_item = item.clone();
                                let select_item = item.clone();
                                let keyboard_item = item.clone();
                                let ds_toggle = disclosure_scope_rc.clone();
                                let df_toggle = defaults_rc.clone();
                                let ds_click = disclosure_scope_rc.clone();
                                let df_click = defaults_rc.clone();
                                let ds_key = disclosure_scope_rc.clone();
                                let df_key = defaults_rc.clone();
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
                                let activate_outline = matches!(
                                    item.context.as_ref(),
                                    Some(TreeContext::OutlineVersion { .. })
                                )
                                .then_some(OutlineVersionActivation {
                                    token: snapshot.token,
                                    revision: snapshot.document.revision,
                                });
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
                                                        let ds = ds_toggle.clone();
                                                        let df = df_toggle.clone();
                                                        rsx! {
                                                            Button {
                                                                attributes,
                                                                variant: ButtonVariant::Ghost,
                                                                id: disclosure_id.clone(),
                                                                class: "min-h-11 min-w-11",
                                                                aria_label: disclosure_label.clone(),
                                                                aria_expanded: is_expanded,
                                                                onclick: move |_| toggle_tree(expanded, &ds, &df, &toggle_item.id),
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
                                        Button {
                                            variant: ButtonVariant::Secondary,
                                            id: "{tree_item_id}",
                                            class: if selected { "flex min-h-8 min-w-0 flex-1 items-center justify-start gap-[9px] rounded-[3px] border-primary bg-selected px-[5px] text-left text-selected-foreground [&_span]:text-selected-foreground" } else { "flex min-h-8 min-w-0 flex-1 items-center justify-start gap-[9px] rounded-[3px] border-transparent bg-transparent px-[5px] text-left hover:bg-accent" },
                                            onclick: move |_| {
                                                let handlers = RowHandlers { on_select, on_navigate, expanded };
                                                activate_row(&select_item, click_scope.clone(), activate_outline, handlers, &ds_click, &df_click);
                                            },
                                            onkeydown: move |event: KeyboardEvent| {
                                                let key = event.data().key().to_string();
                                                if key == "Enter" || key == " " {
                                                    event.prevent_default();
                                                    let handlers = RowHandlers { on_select, on_navigate, expanded };
                                                    activate_row(&keyboard_item, key_scope.clone(), activate_outline, handlers, &ds_key, &df_key);
                                                } else if let Some((dx, dy)) = match key.as_str() {
                                                    "ArrowLeft" => Some((-1, 0)),
                                                    "ArrowRight" => Some((1, 0)),
                                                    "ArrowUp" => Some((0, 1)),
                                                    "ArrowDown" => Some((0, -1)),
                                                    _ => None,
                                                } {
                                                    let standalone = matches!(
                                                        keyboard_item.context.as_ref(),
                                                        Some(TreeContext::Component { matrix_id: None, .. })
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
                            if selection_count > 0 { "{selection_count} selected" } else { "Select an object to edit" }
                        }
                    }
                }
            }
        }
    }
}
