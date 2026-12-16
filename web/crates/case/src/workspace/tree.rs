//! Case Objects tree, visibility/color actions, and tree admission helpers.
use crate::case_display::{is_visible, preference_ids};
use crate::mechanical_settings::MechanicalSettingsFeedback;
use crate::runtime::{CadScene, Runtime};
use crate::shared_viewer::{CaseDisplay, CaseSelection};

#[derive(Clone, Copy)]
pub struct CaseWorkspaceState {
    pub(super) selection: CaseSelection,
    pub(super) tree_expanded: Signal<BTreeSet<String>>,
    pub(super) edit_mode: Signal<Option<usize>>,
    pub(super) request_sequence: CopyValue<u64>,
    pub(super) feedback: Signal<Rc<[MechanicalSettingsFeedback]>>,
}
use boardstudio_application::{ReadModel, Scope, SelectionMode};
use boardstudio_model::model::{
    BodyRole, MechanicalAssembly, MechanicalGasketSupport, PartDescriptor, ProjectDoc,
};
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    selection::{self, SelectionAdapter},
    tree::{SelectionSource, TreeSelectRequest},
};
use boardstudio_web_ui_shared::ui::{
    icons::ChevronDown,
    toggle_group::{ToggleGroup, ToggleItem},
};
use dioxus::prelude::*;
use std::{collections::BTreeSet, rc::Rc};

#[derive(Clone)]
pub(super) enum TreeAction {
    SelectAssembly {
        scope: Scope,
        board_id: String,
        instance_id: Option<String>,
    },
    NavigateAssembly {
        scope: Scope,
        board_id: String,
        instance_id: Option<String>,
    },
    SelectLayer {
        scope: Scope,
        layer_id: String,
    },
}

#[derive(Clone)]
pub(super) struct DisplayRequest {
    pub(super) target_scope: Scope,
    pub(super) id: String,
    pub(super) action: DisplayAction,
}

#[derive(Clone)]
pub(super) enum DisplayAction {
    ToggleVisibility,
    SetColor(String),
    ResetColor,
}

pub(super) struct ObjectsInput<'a> {
    pub(super) model: &'a ReadModel,
    pub(super) scope: Option<Scope>,
    pub(super) instance_scope_pending: bool,
    pub(super) scene: Option<Rc<CadScene>>,
    pub(super) selected_context: Signal<Option<boardstudio_web_ui_model::tree::ScopedTreeContext>>,
    pub(super) selected_layer_id: String,
    pub(super) case_selection: CaseSelection,
    pub(super) expanded: Signal<BTreeSet<String>>,
    pub(super) on_action: EventHandler<TreeAction>,
    pub(super) on_select: EventHandler<TreeSelectRequest>,
    pub(super) on_display: EventHandler<DisplayRequest>,
    pub(super) on_open_settings: EventHandler<()>,
}

#[derive(Clone)]
struct Row {
    id: String,
    label: String,
    detail: Option<String>,
    level: usize,
    expanded: Option<bool>,
    selectable: bool,
    selected: bool,
    action: Option<TreeAction>,
    part_context: Option<TreeSelectRequest>,
    visibility_id: Option<String>,
    visible: bool,
}

pub(super) fn objects(input: ObjectsInput<'_>) -> Element {
    if input.instance_scope_pending {
        return rsx! { p { role: "status", "Selecting physical assembly…" } };
    }
    let Some(snap) = input.model.accepted.as_ref() else {
        return rsx! { p { role: "status", "Open a saved keyboard to inspect its Case assembly." } };
    };
    let Some(scope) = input.scope.clone().filter(|s| {
        s.document_id == snap.document.id
            && s.session_epoch == snap.session_epoch
            && s.board_id == input.model.active_board_id
    }) else {
        return rsx! { p { role: "status", "The current Case scope is not ready." } };
    };
    let doc = snap.document.as_ref();
    let Some(board) = doc.boards.iter().find(|b| b.id == scope.board_id) else {
        return rsx! { p { role: "alert", "The selected Case board is unavailable." } };
    };
    let active_root_id = scope
        .instance_id
        .clone()
        .unwrap_or_else(|| scope.board_id.clone());
    let live_scene = input.scene.as_ref().filter(|s| {
        crate::case_generation_lifecycle::same_owner_completed_scene_for_display(
            s.fidelity, &s.scope, &scope,
        )
    });
    let prev_geom = live_scene.is_some_and(|s| s.token != snap.token);
    let mechanical = live_scene.and_then(|s| s.mechanical.as_ref());
    let active_layer = if input.selected_layer_id == "pcb" {
        "pcb"
    } else if let Some(a) = mechanical {
        if a.part_descriptors
            .iter()
            .any(|d| d.id == input.selected_layer_id)
            || a.stack.iter().any(|l| l.id == input.selected_layer_id)
            || (input.selected_layer_id == "gaskets" && !a.gasket_supports.is_empty())
            || (input.selected_layer_id.starts_with("gasket:")
                && live_scene.is_some_and(|s| {
                    s.result
                        .bodies
                        .iter()
                        .any(|b| b.id == input.selected_layer_id)
                }))
        {
            input.selected_layer_id.as_str()
        } else {
            ""
        }
    } else {
        ""
    };
    let cur_ctx = input
        .selected_context
        .read()
        .clone()
        .filter(|s| s.scope == scope);
    let expanded_set = input.expanded.read().clone();
    let display = input.case_selection.display_value(&scope);
    let board_parts: BTreeSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    let parts: Vec<_> = doc
        .parts
        .iter()
        .filter(|p| board_parts.contains(p.id.as_str()))
        .collect();

    let mut rows = Vec::new();
    for inst in case_roots(doc) {
        let root_scope = assembly_display_scope(&scope, &inst.board_id, inst.instance_id.clone());
        let root_disp = input.case_selection.display_value(&root_scope);
        let root_key = format!("case-assembly:{}", inst.id);
        let active = inst.id == active_root_id && inst.board_id == scope.board_id;
        let collapsed = expanded_set.contains(&root_key);
        rows.push(Row {
            id: root_key.clone(),
            label: format!("{} case assembly", assembly_label(&inst.name)),
            detail: prev_geom.then(|| "Previous geometry".into()),
            level: 0,
            expanded: Some(active && !collapsed),
            selectable: true,
            selected: active && active_layer.is_empty(),
            action: Some(TreeAction::SelectAssembly {
                scope: scope.clone(),
                board_id: inst.board_id.clone(),
                instance_id: inst.instance_id.clone(),
            }),
            part_context: None,
            visibility_id: Some("Assembly".into()),
            visible: is_visible(&root_disp, "Assembly"),
        });
        if !active || collapsed {
            continue;
        }
        if let Some(a) = mechanical {
            let live_body_ids: BTreeSet<&str> = live_scene
                .map(|s| s.result.bodies.iter().map(|b| b.id.as_str()).collect())
                .unwrap_or_default();
            append_mechanical_rows(
                &mut rows,
                a,
                &MechanicalRowContext {
                    scope: &scope,
                    display: &display,
                    expanded_set: &expanded_set,
                    active_layer,
                    prev_geom,
                    live_body_ids: &live_body_ids,
                },
            );
        }
        let pcb_key = format!("case-pcb:{}", inst.id);
        let pcb_open = expanded_set.contains(&pcb_key);
        rows.push(Row {
            id: pcb_key,
            label: "PCB".into(),
            detail: Some(format!("{} components", parts.len())),
            level: 1,
            expanded: Some(pcb_open),
            selectable: true,
            selected: active_layer == "pcb",
            action: Some(TreeAction::SelectLayer {
                scope: scope.clone(),
                layer_id: "pcb".into(),
            }),
            part_context: None,
            visibility_id: Some("pcb".into()),
            visible: is_visible(&display, "pcb"),
        });
        if pcb_open {
            let source = SelectionSource::new(input.model);
            for p in &parts {
                let req = source
                    .as_ref()
                    .and_then(|source| source.part(&p.id))
                    .map(|context| TreeSelectRequest {
                        scope: scope.clone(),
                        context,
                        mode: SelectionMode::Replace,
                        activate_outline: None,
                    });
                let sel = req
                    .as_ref()
                    .is_some_and(|r| cur_ctx.as_ref().is_some_and(|c| c.context == r.context));
                let detail = doc
                    .definitions
                    .iter()
                    .find(|d| d.id == p.definition_id)
                    .map_or("Component", |d| d.name.as_str())
                    .to_owned();
                rows.push(Row {
                    id: format!("Case:{}", p.id),
                    label: p.reference.clone(),
                    detail: Some(detail),
                    level: 2,
                    expanded: None,
                    selectable: req.is_some(),
                    selected: sel,
                    action: None,
                    part_context: req,
                    visibility_id: Some(p.reference.clone()),
                    visible: is_visible(&display, &p.reference),
                });
            }
        }
    }

    let (toggle_scope, on_select, on_action, on_display, on_open_settings) = (
        input.expanded,
        input.on_select,
        input.on_action,
        input.on_display,
        input.on_open_settings,
    );
    rsx! {
        div { class: "od-panel-stack",
            boardstudio_web_ui_shared::inspector_primitives::PanelSection {
                title: "Case assembly tree".to_owned(),
                badge: format!("{} items", rows.len()),
                div { role: "tree", "aria-label": "Case assembly", class: "objects-tree-list",
                    for row in rows {
                        {
                            let (rk, ra, pr, vis_id, vis, sel) = (row.id.clone(), row.action.clone(), row.part_context.clone(), row.visibility_id.clone(), row.visible, row.selected);
                            let label_id = format!("m1-object-tree-{rk}");
                            let vis_scope = ra.as_ref().and_then(|a| match a {
                                TreeAction::SelectAssembly { scope, board_id, instance_id } => Some(assembly_display_scope(scope, board_id, instance_id.clone())),
                                _ => None,
                            }).unwrap_or_else(|| scope.clone());
                            let (rk_d, ra_d, rk_c, ra_c, pr_c, sc_c) = (rk.clone(), ra.clone(), rk.clone(), ra, pr, scope.clone());
                            rsx! {
                                div { key: "{rk}", class: "objects-tree-row", style: "padding-left: {row.level * 14}px",
                                    role: "treeitem", "aria-labelledby": "{label_id}", "aria-level": "{row.level + 1}", "aria-selected": "{sel}",
                                    "aria-expanded": if let Some(e) = row.expanded { "{e}" },
                                    if let Some(exp) = row.expanded {
                                        button {
                                            r#type: "button",
                                            id: format!("{label_id}-disclosure"),
                                            class: "objects-tree-disclosure",
                                            aria_label: format!("{} {}", if exp { "Collapse" } else { "Expand" }, row.label),
                                            aria_expanded: exp,
                                            onclick: move |_| {
                                                if let Some(a) = inactive_assembly_navigation(&ra_d) { on_action.call(a); }
                                                else { toggle_tree(toggle_scope, &rk_d); }
                                            },
                                            ChevronDown { class: if exp { "size-3" } else { "size-3 -rotate-90" } }
                                        }
                                    } else {
                                        span { class: "objects-tree-spacer", "aria-hidden": "true" }
                                    }
                                    button {
                                        r#type: "button",
                                        id: "{label_id}",
                                        disabled: !row.selectable,
                                        class: if sel { "objects-tree-item is-selected" } else { "objects-tree-item" },
                                        onclick: move |_| {
                                            if let Some(a) = ra_c.clone() { on_action.call(a); }
                                            if let Some(r) = pr_c.clone() { on_action.call(TreeAction::SelectLayer { scope: sc_c.clone(), layer_id: "pcb".into() }); on_select.call(r); }
                                            if matches!(ra_c.as_ref(), Some(TreeAction::SelectAssembly { .. })) && toggle_scope.read().contains(&rk_c) { toggle_tree(toggle_scope, &rk_c); }
                                        },
                                        span { class: "objects-tree-label", "{row.label}" }
                                        if let Some(d) = row.detail { span { class: "objects-tree-meta", "{d}" } }
                                    }
                                    if let Some(id) = vis_id {
                                        ToggleGroup { aria_label: "{row.label} visibility",
                                            pressed: Some(if vis { [0].into_iter().collect() } else { Default::default() }),
                                            on_pressed_change: move |next: std::collections::HashSet<usize>| if next.contains(&0) != vis {
                                                on_display.call(DisplayRequest { target_scope: vis_scope.clone(), id: id.clone(), action: DisplayAction::ToggleVisibility });
                                            },
                                            ToggleItem { index: 0usize, aria_label: if vis { "Hide {row.label}" } else { "Show {row.label}" }, class: "h-6 w-6 min-h-6 min-w-6 p-0 [@media(pointer:coarse)]:min-h-control-touch [@media(pointer:coarse)]:min-w-control-touch",
                                                if vis {
                                                    boardstudio_web_ui_shared::ui::icons::Eye { class: "size-3.5" }
                                                } else {
                                                    boardstudio_web_ui_shared::ui::icons::EyeOff { class: "size-3.5" }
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

            crate::cad_presentation::CaseBuildOutputCard {
                on_open_settings,
            }
        }
    }
}

fn live_case_snapshot(
    store: AppStore,
    runtime: &Runtime,
) -> Option<(Scope, boardstudio_application::AcceptedSnapshot)> {
    if *store.workspace.peek() != Workspace::Case {
        return None;
    }
    let model = runtime.model();
    let scope = runtime.scope()?;
    if !store.instance_selection.is_current(&model) {
        return None;
    }
    let snap = model.accepted?;
    if scope.document_id != snap.document.id
        || scope.session_epoch != snap.session_epoch
        || scope.board_id != model.active_board_id
        || scope.instance_id != model.active_instance_id
    {
        return None;
    }
    Some((scope, snap))
}

fn root_exists(doc: &ProjectDoc, board_id: &str, instance_id: Option<&str>) -> bool {
    if let Some(iid) = instance_id {
        doc.hardware.as_ref().is_some_and(|h| {
            h.instances
                .iter()
                .any(|i| i.id == iid && i.board_id == board_id)
        })
    } else {
        doc.boards.iter().any(|b| b.id == board_id)
    }
}

pub(super) fn apply_tree_action(
    action: TreeAction,
    store: AppStore,
    runtime: &Rc<Runtime>,
    adapter: &SelectionAdapter,
    case_state: CaseWorkspaceState,
    on_navigate: EventHandler<(Scope, String, Option<String>)>,
) {
    let Some((live_scope, snap)) = live_case_snapshot(store, runtime) else {
        return;
    };
    let action_scope = match &action {
        TreeAction::SelectAssembly { scope, .. }
        | TreeAction::NavigateAssembly { scope, .. }
        | TreeAction::SelectLayer { scope, .. } => scope,
    };
    if action_scope != &live_scope {
        return;
    }
    let target = case_state.selection().target;
    match action {
        TreeAction::SelectAssembly {
            scope,
            board_id,
            instance_id,
        } if root_exists(&snap.document, &board_id, instance_id.as_deref()) => {
            target.clear_layer_for_scope(&scope);
            selection::clear_selection(runtime, adapter);
            on_navigate.call((scope, board_id, instance_id));
        }
        TreeAction::NavigateAssembly {
            scope,
            board_id,
            instance_id,
        } if root_exists(&snap.document, &board_id, instance_id.as_deref()) => {
            on_navigate.call((scope, board_id, instance_id));
        }
        TreeAction::SelectLayer { scope, layer_id } => {
            let ok = layer_id == "pcb"
                || runtime.cad_scene().is_some_and(|s| {
                    crate::case_generation_lifecycle::same_owner_completed_scene_for_display(
                        s.fidelity, &s.scope, &scope,
                    ) && if layer_id == "gaskets" {
                        s.mechanical
                            .as_ref()
                            .is_some_and(|a| !a.gasket_supports.is_empty())
                    } else if layer_id.starts_with("gasket:") {
                        s.result.bodies.iter().any(|b| b.id == layer_id)
                    } else {
                        s.mechanical.as_ref().is_some_and(|a| {
                            a.part_descriptors.iter().any(|d| d.id == layer_id)
                                || a.stack.iter().any(|l| l.id == layer_id)
                        })
                    }
                });
            if ok {
                target.select_layer(scope, layer_id);
                selection::clear_selection(runtime, adapter);
            }
        }
        _ => {}
    }
}

pub(super) fn apply_display_request(
    request: DisplayRequest,
    store: AppStore,
    runtime: &Runtime,
    case_state: CaseWorkspaceState,
) {
    let Some((_, snap)) = live_case_snapshot(store, runtime) else {
        return;
    };
    if request.target_scope.session_epoch != snap.session_epoch
        || request.target_scope.document_id != snap.document.id
        || !root_exists(
            &snap.document,
            &request.target_scope.board_id,
            request.target_scope.instance_id.as_deref(),
        )
    {
        return;
    }
    let cs = case_state.selection();
    let mut display = cs.display_value(&request.target_scope);
    match request.action {
        DisplayAction::ToggleVisibility => toggle_visibility_value(&mut display, &request.id),
        DisplayAction::SetColor(color) => display.set_color(&request.id, &color),
        DisplayAction::ResetColor => display.set_color(&request.id, ""),
    }
    cs.save_display(&request.target_scope, display);
}

fn inactive_assembly_navigation(action: &Option<TreeAction>) -> Option<TreeAction> {
    let Some(TreeAction::SelectAssembly {
        scope,
        board_id,
        instance_id,
    }) = action
    else {
        return None;
    };
    (scope.board_id != *board_id || scope.instance_id != *instance_id).then(|| {
        TreeAction::NavigateAssembly {
            scope: scope.clone(),
            board_id: board_id.clone(),
            instance_id: instance_id.clone(),
        }
    })
}

struct CaseRoot {
    id: String,
    instance_id: Option<String>,
    board_id: String,
    name: String,
}

fn case_roots(doc: &ProjectDoc) -> Vec<CaseRoot> {
    let insts: Vec<_> = doc
        .hardware
        .as_ref()
        .map(|h| {
            h.instances
                .iter()
                .map(|i| CaseRoot {
                    id: i.id.clone(),
                    instance_id: Some(i.id.clone()),
                    board_id: i.board_id.clone(),
                    name: i.name.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    if !insts.is_empty() {
        return insts;
    }
    doc.boards
        .iter()
        .map(|b| CaseRoot {
            id: b.id.clone(),
            instance_id: None,
            board_id: b.id.clone(),
            name: b.name.clone(),
        })
        .collect()
}

fn assembly_display_scope(scope: &Scope, board_id: &str, instance_id: Option<String>) -> Scope {
    Scope {
        session_epoch: scope.session_epoch,
        scope_epoch: scope.scope_epoch,
        document_id: scope.document_id.clone(),
        board_id: board_id.to_owned(),
        instance_id,
    }
}

fn toggle_visibility_value(display: &mut CaseDisplay, id: &str) {
    let aliases = preference_ids(id);
    if aliases.iter().all(|a| display.hidden.contains(a)) {
        display.hidden.retain(|h| !aliases.contains(h));
    } else {
        for a in aliases {
            if !display.hidden.contains(&a) {
                display.hidden.push(a);
            }
        }
    }
}

fn assembly_label(name: &str) -> String {
    let trimmed = [" half", " PCB"]
        .into_iter()
        .find_map(|s| {
            name.get(name.len().checked_sub(s.len())?..)
                .filter(|t| t.eq_ignore_ascii_case(s))
                .map(|_| &name[..name.len() - s.len()])
        })
        .unwrap_or(name);
    let mut c = trimmed.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum TreeRoleGroup {
    Enclosure,
    ModulesAndAttachments,
    SoftElements,
}

impl TreeRoleGroup {
    const ALL: [Self; 3] = [
        Self::Enclosure,
        Self::ModulesAndAttachments,
        Self::SoftElements,
    ];

    fn slug(self) -> &'static str {
        match self {
            Self::Enclosure => "enclosure",
            Self::ModulesAndAttachments => "modules",
            Self::SoftElements => "soft-elements",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Enclosure => "Enclosure",
            Self::ModulesAndAttachments => "Modules & Attachments",
            Self::SoftElements => "Soft elements",
        }
    }
}

fn role_group(role: BodyRole) -> TreeRoleGroup {
    match role {
        BodyRole::TopCase | BodyRole::BottomCase | BodyRole::MidLayer | BodyRole::Plate => {
            TreeRoleGroup::Enclosure
        }
        BodyRole::Weight
        | BodyRole::SidePanel
        | BodyRole::Badge
        | BodyRole::PortInsert
        | BodyRole::Spacer => TreeRoleGroup::ModulesAndAttachments,
        BodyRole::Foam | BodyRole::GasketElement => TreeRoleGroup::SoftElements,
    }
}

fn descriptor_label(descriptor: &PartDescriptor) -> String {
    if descriptor.label.is_empty() {
        descriptor.role.default_label().to_owned()
    } else {
        descriptor.label.clone()
    }
}

struct MechanicalRowContext<'a> {
    scope: &'a Scope,
    display: &'a CaseDisplay,
    expanded_set: &'a BTreeSet<String>,
    active_layer: &'a str,
    prev_geom: bool,
    live_body_ids: &'a BTreeSet<&'a str>,
}

fn append_mechanical_rows(
    rows: &mut Vec<Row>,
    assembly: &MechanicalAssembly,
    ctx: &MechanicalRowContext<'_>,
) {
    let MechanicalRowContext {
        scope,
        display,
        expanded_set,
        active_layer,
        prev_geom,
        live_body_ids,
    } = *ctx;
    let descriptors: Vec<&PartDescriptor> = assembly
        .part_descriptors
        .iter()
        .filter(|d| d.id != "pcb" && !d.id.starts_with("gasket:"))
        .collect();

    for group in TreeRoleGroup::ALL {
        let group_items: Vec<&PartDescriptor> = descriptors
            .iter()
            .copied()
            .filter(|d| role_group(d.role) == group)
            .collect();
        let has_gaskets =
            group == TreeRoleGroup::SoftElements && !assembly.gasket_supports.is_empty();
        let item_count = group_items.len() + usize::from(has_gaskets);
        if item_count == 0 {
            continue;
        }
        let group_key = format!("case-group:{}:{}", scope.board_id, group.slug());
        let open = !expanded_set.contains(&group_key);
        let count_label = if item_count == 1 {
            "1 item".to_owned()
        } else {
            format!("{item_count} items")
        };
        rows.push(Row {
            id: group_key,
            label: group.label().into(),
            detail: Some(count_label),
            level: 1,
            expanded: Some(open),
            selectable: false,
            selected: false,
            action: None,
            part_context: None,
            visibility_id: None,
            visible: true,
        });
        if !open {
            continue;
        }
        let mut label_counts = std::collections::BTreeMap::<String, usize>::new();
        for descriptor in &group_items {
            *label_counts
                .entry(descriptor_label(descriptor))
                .or_insert(0) += 1;
        }
        for descriptor in group_items {
            let base_label = descriptor_label(descriptor);
            let label = if label_counts.get(&base_label).copied().unwrap_or(0) > 1 {
                let suffix = descriptor
                    .id
                    .rsplit_once(':')
                    .or_else(|| descriptor.id.rsplit_once('/'))
                    .map(|(_, tail)| tail)
                    .unwrap_or(descriptor.id.as_str());
                format!("{base_label} · {suffix}")
            } else {
                base_label
            };
            rows.push(Row {
                id: format!("case-generated:{}", descriptor.id),
                label,
                detail: prev_geom.then(|| "Previous geometry".into()),
                level: 2,
                expanded: None,
                selectable: true,
                selected: active_layer == descriptor.id,
                action: Some(TreeAction::SelectLayer {
                    scope: scope.clone(),
                    layer_id: descriptor.id.clone(),
                }),
                part_context: None,
                visibility_id: Some(descriptor.id.clone()),
                visible: is_visible(display, &descriptor.id),
            });
        }
        if has_gaskets {
            let gk = format!("case-gaskets:{}", scope.board_id);
            let gaskets_open = expanded_set.contains(&gk);
            rows.push(Row {
                id: gk,
                label: "Gaskets".into(),
                detail: Some(format!("{} pairs", assembly.gasket_supports.len())),
                level: 2,
                expanded: Some(gaskets_open),
                selectable: true,
                selected: active_layer == "gaskets",
                action: Some(TreeAction::SelectLayer {
                    scope: scope.clone(),
                    layer_id: "gaskets".into(),
                }),
                part_context: None,
                visibility_id: Some("gaskets".into()),
                visible: is_visible(display, "gaskets"),
            });
            if gaskets_open {
                for (idx, g) in assembly.gasket_supports.iter().enumerate() {
                    let gid = crate::mechanical_settings::gasket_lower_layer(&g.id);
                    rows.push(Row {
                        id: format!("case-generated:{gid}"),
                        label: format!("Gasket {} · {}", idx + 1, gasket_side(g)),
                        detail: Some(format!("{} × {} mm", g.length, g.width)),
                        level: 3,
                        expanded: None,
                        selectable: live_body_ids.contains(gid.as_str()),
                        selected: active_layer == gid
                            || active_layer == format!("gasket:{}:upper", g.id),
                        action: Some(TreeAction::SelectLayer {
                            scope: scope.clone(),
                            layer_id: gid.clone(),
                        }),
                        part_context: None,
                        visibility_id: Some(gid.clone()),
                        visible: is_visible(display, &gid),
                    });
                }
            }
        }
    }

    for l in assembly.stack.iter().filter(|l| {
        l.id != "pcb"
            && !l.id.starts_with("gasket:")
            && !assembly.part_descriptors.iter().any(|d| d.id == l.id)
    }) {
        rows.push(Row {
            id: format!("case-generated:{}", l.id),
            label: if l.id == "battery" {
                "Battery".into()
            } else {
                l.id.clone()
            },
            detail: prev_geom.then(|| "Previous geometry".into()),
            level: 1,
            expanded: None,
            selectable: true,
            selected: active_layer == l.id,
            action: Some(TreeAction::SelectLayer {
                scope: scope.clone(),
                layer_id: l.id.clone(),
            }),
            part_context: None,
            visibility_id: Some(l.id.clone()),
            visible: is_visible(display, &l.id),
        });
    }
}

fn gasket_side(g: &MechanicalGasketSupport) -> &'static str {
    if g.normal.x.abs() > g.normal.y.abs() {
        if g.normal.x > 0.0 { "Right" } else { "Left" }
    } else if g.normal.y > 0.0 {
        "Top"
    } else {
        "Bottom"
    }
}

fn toggle_tree(mut expanded: Signal<BTreeSet<String>>, id: &str) {
    let mut s = expanded.write();
    if !s.remove(id) {
        s.insert(id.to_owned());
    }
}

#[cfg(test)]
mod tests;
