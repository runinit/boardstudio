//! Shared Objects tree and board-add action used by PCB, Keycaps, and Layout.
//!
//! Layout-only forms (matrix setup, existing half, add-object popover) stay in
//! `boardstudio-web-layout` and can pass their optional header/alert elements
//! into this shared tree.
use crate::keyboard::stop_space_pan;
use crate::runtime::Runtime;
use crate::ui::{
    alert::{Alert, AlertDescription, AlertVariant},
    icons::ChevronDown,
    select::{Select, SelectOption},
    tooltip::{Tooltip, TooltipContent, TooltipTrigger},
};
use boardstudio_application::{AcceptedSnapshot, ReadModel, Scope, SelectionMode, SessionEpoch};
use boardstudio_web_ui_model::{
    selection,
    tree::{
        self, AcceptedSource, OutlineVersionActivation, ScopedTreeContext, TreeContext, TreeItem,
        TreeKind, TreeNudgeRequest, TreeSelectRequest, grouped_part_tree,
    },
};
use dioxus::prelude::*;
use std::{collections::BTreeSet, rc::Rc};

pub fn stored_object_view() -> bool {
    crate::dom::storage_get("boardstudio:v2:object-view").as_deref() == Some("part")
}

pub fn store_object_view(by_part: bool) {
    crate::dom::storage_set(
        "boardstudio:v2:object-view",
        if by_part { "part" } else { "layout" },
    );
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

struct TreeDisclosure {
    scope: DisclosureScope,
    defaults: BTreeSet<String>,
    extra: Option<BTreeSet<String>>,
}

fn expanded_for_render(stored: &StoredExpansion, d: &TreeDisclosure) -> BTreeSet<String> {
    let mut current = d.defaults.clone();
    if stored.0 == d.scope {
        current.extend(stored.1.iter().cloned());
    }
    if let Some(extra) = d.extra.as_ref() {
        current.extend(extra.iter().cloned());
    }
    current
}

fn toggle_tree(
    mut expanded: Signal<StoredExpansion>,
    d: &TreeDisclosure,
    on_toggle_extra: Option<EventHandler<()>>,
    id: &str,
) {
    let mut current = expanded_for_render(&expanded.peek(), d);
    if !current.remove(id) {
        current.insert(id.to_owned());
    }
    expanded.set((d.scope.clone(), current));
    if let Some(cb) = on_toggle_extra {
        cb.call(());
    }
}

#[derive(Clone, Copy)]
struct RowHandlers {
    on_select: EventHandler<TreeSelectRequest>,
    on_navigate: EventHandler<(Scope, String, Option<String>)>,
    on_row_selected: Option<EventHandler<(Scope, TreeContext)>>,
    on_toggle_extra: Option<EventHandler<()>>,
    expanded: Signal<StoredExpansion>,
}

fn activate_row(
    item: &TreeItem,
    scope: Option<Scope>,
    activate_outline: Option<OutlineVersionActivation>,
    handlers: RowHandlers,
    d: &TreeDisclosure,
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
                scope: scope.clone(),
                context: context.clone(),
                mode: SelectionMode::Replace,
                activate_outline,
            });
            if let Some(cb) = handlers.on_row_selected {
                cb.call((scope, context));
            }
        }
        if item.kind == TreeKind::Board && item.expanded != Some(true) {
            toggle_tree(handlers.expanded, d, handlers.on_toggle_extra, &item.id);
        }
    } else if item.expandable {
        toggle_tree(handlers.expanded, d, handlers.on_toggle_extra, &item.id);
    }
}

/// Shared read/select/nudge/board-add Objects tree for Layout, Export, Keycaps, and PCB.
#[component]
pub fn SharedObjectsTree(
    selected_context: Signal<Option<ScopedTreeContext>>,
    on_select: EventHandler<TreeSelectRequest>,
    on_navigate: EventHandler<(Scope, String, Option<String>)>,
    on_nudge: EventHandler<TreeNudgeRequest>,
    #[props(default)] header_action: Option<Element>,
    #[props(default)] top_slot: Option<Element>,
    #[props(default)] placement_error: Option<String>,
    #[props(default)] hide_tree: bool,
    #[props(default)] extra_expanded: Option<BTreeSet<String>>,
    #[props(default)] on_toggle_extra: Option<EventHandler<()>>,
    #[props(default)] on_row_selected: Option<EventHandler<(Scope, TreeContext)>>,
    #[props(default)] title: Option<&'static str>,
    #[props(default)] embedded: bool,
) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let store = boardstudio_web_ui_model::try_use_app_store();
    if let Some(store) = store {
        let _ = store.scope.read();
        let _ = store.selection.read();
        let _ = store.scene.read();
        let _ = store.snapshot_meta.read();
    }
    let model = runtime.model();
    let Some(snapshot) = model.accepted.clone() else {
        return rsx! {};
    };
    let active_scope = runtime.scope();
    rsx! {
        SharedObjectsTreeBody {
            selected_context: selected_context,
            on_select: on_select,
            on_navigate: on_navigate,
            on_nudge: on_nudge,
            header_action: header_action,
            top_slot: top_slot,
            placement_error: placement_error,
            hide_tree: hide_tree,
            extra_expanded: extra_expanded,
            on_toggle_extra: on_toggle_extra,
            on_row_selected: on_row_selected,
            title: title,
            embedded: embedded,
            snapshot: snapshot,
            model: model,
            active_scope: active_scope,
        }
    }
}

/// Mounted only while an accepted snapshot exists, so the disclosure signals
/// and tree memos below initialize once per snapshot and never run
/// conditionally.
#[component]
fn SharedObjectsTreeBody(
    selected_context: Signal<Option<ScopedTreeContext>>,
    on_select: EventHandler<TreeSelectRequest>,
    on_navigate: EventHandler<(Scope, String, Option<String>)>,
    on_nudge: EventHandler<TreeNudgeRequest>,
    header_action: Option<Element>,
    top_slot: Option<Element>,
    placement_error: Option<String>,
    hide_tree: bool,
    extra_expanded: Option<BTreeSet<String>>,
    on_toggle_extra: Option<EventHandler<()>>,
    on_row_selected: Option<EventHandler<(Scope, TreeContext)>>,
    title: Option<&'static str>,
    embedded: bool,
    snapshot: AcceptedSnapshot,
    model: ReadModel,
    active_scope: Option<Scope>,
) -> Element {
    let store = boardstudio_web_ui_model::try_use_app_store();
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
    let disclosure = Rc::new(TreeDisclosure {
        scope: (
            snapshot.session_epoch,
            document.id.clone(),
            board_id.clone(),
        ),
        defaults,
        extra: extra_expanded,
    });
    let expanded = use_signal(|| (disclosure.scope.clone(), disclosure.defaults.clone()));
    let current_expanded = expanded_for_render(&expanded.read(), &disclosure);
    let mut by_part = use_signal(stored_object_view);
    let source = AcceptedSource(snapshot.clone());
    let grouping_choice =
        use_memo(move || Some(if by_part() { "part" } else { "layout" }.to_owned()));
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
    let handlers = RowHandlers {
        on_select,
        on_navigate,
        on_row_selected,
        on_toggle_extra,
        expanded,
    };
    let section_title = title.unwrap_or("Assembly tree");
    let pane_class = if embedded {
        "objects-tree-pane is-embedded"
    } else {
        "objects-tree-pane"
    };
    rsx! {
        aside { class: "{pane_class}", "aria-label": "{section_title}",
            onkeydown: stop_space_pan,
            div { class: "objects-tree-header",
                span { class: "objects-section-title", "{section_title}" }
                div { class: "objects-tree-actions",
                    if !hide_tree {
                        Select {
                            class: "objects-group-select",
                            aria_label: "Group objects by",
                            value: Some(grouping_choice.into()),
                            on_value_change: move |value: Option<String>| {
                                if let Some(value) = value {
                                    let next = value == "part";
                                    by_part.set(next);
                                    store_object_view(next);
                                }
                            },
                            SelectOption { class: crate::inspector_fields::TOUCH_CLS, index: 0usize, value: "layout", text_value: "By layout", "By layout" }
                            SelectOption { class: crate::inspector_fields::TOUCH_CLS, index: 1usize, value: "part", text_value: "By part", "By part" }
                        }
                    }
                    if let Some(action) = header_action { {action} }
                }
            }
            if let Some(top) = top_slot { {top} }
            if let Some(error) = placement_error {
                Alert { variant: AlertVariant::Destructive, AlertDescription { "{error}" } }
            }
            if !hide_tree {
                div { class: "flex min-h-0 flex-1 flex-col",
                    div {
                        role: "tree",
                        "aria-label": "CAD structure",
                        class: "objects-tree-list",
                        for item in items.iter().cloned() {
                            {
                                let selected = item.context.as_ref().is_some_and(|context| {
                                    current_context.as_ref().is_some_and(|current| current.context == *context)
                                });
                                let tree_item_id = format!("m1-object-tree-{}", item.id);
                                let toggle_item = item.clone();
                                let select_item = item.clone();
                                let keyboard_item = item.clone();
                                let (d_toggle, d_click, d_key) = (disclosure.clone(), disclosure.clone(), disclosure.clone());
                                let is_expanded = item.expanded == Some(true);
                                let disclosure_label = format!("{} {}", if is_expanded { "Collapse" } else { "Expand" }, item.label);
                                let disclosure_id = format!("{tree_item_id}-disclosure");
                                let tooltip_label = disclosure_label.clone();
                                let nudge_on_key = on_nudge;
                                let (click_scope, key_scope) = (active_scope.clone(), active_scope.clone());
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
                                        class: "objects-tree-row",
                                        style: "padding-left: {10 + item.level * 14}px",
                                        role: "treeitem",
                                        "aria-labelledby": "{tree_item_id}",
                                        "aria-level": "{item.level + 1}",
                                        "aria-selected": "{selected}",
                                        "aria-expanded": if item.expandable { "{is_expanded}" },
                                        if item.expandable {
                                            Tooltip {
                                                TooltipTrigger {
                                                    r#as: move |attributes: Vec<Attribute>| {
                                                        let toggle_item = toggle_item.clone();
                                                        let d = d_toggle.clone();
                                                        rsx! {
                                                            button {
                                                                r#type: "button",
                                                                id: disclosure_id.clone(),
                                                                class: "objects-tree-disclosure",
                                                                aria_label: disclosure_label.clone(),
                                                                aria_expanded: is_expanded,
                                                                onclick: move |_| toggle_tree(expanded, &d, on_toggle_extra, &toggle_item.id),
                                                                ..attributes,
                                                                ChevronDown { class: if is_expanded { "size-3" } else { "size-3 -rotate-90" } }
                                                            }
                                                        }
                                                    },
                                                }
                                                TooltipContent { "{tooltip_label}" }
                                            }
                                        } else {
                                            span { class: "objects-tree-spacer", "aria-hidden": "true" }
                                        }
                                        button {
                                            r#type: "button",
                                            id: "{tree_item_id}",
                                            class: if selected { "objects-tree-item is-selected" } else { "objects-tree-item" },
                                            onclick: move |_| activate_row(&select_item, click_scope.clone(), activate_outline, handlers, &d_click),
                                            onkeydown: move |event: KeyboardEvent| {
                                                let key = event.data().key().to_string();
                                                if key == "Enter" || key == " " {
                                                    event.prevent_default();
                                                    activate_row(&keyboard_item, key_scope.clone(), activate_outline, handlers, &d_key);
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
                                            span { class: "objects-tree-glyph", {tree_glyph(item.kind)} }
                                            span { class: "objects-tree-label",
                                                "{item.label}"
                                            }
                                            if let Some(detail) = item.detail {
                                                span { class: "objects-tree-meta", "{detail}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod behavior_tests;
