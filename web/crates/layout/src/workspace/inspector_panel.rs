//! The Layout workspace Inspector panel: scope crumbs, relationship lines,
//! and the full inspector body.

//! Layout vertical-slice workspace root, Objects dock, Inspector, toolbar, and status footer.

use crate::board_inspector::{self};
use crate::canvas_interaction::CanvasMode;
use crate::inspector::{self};
use crate::layout_key_selection_actions::SelectedKeysActions;
use crate::layout_matrix_relations::{matrix_context_relations, relation_target_request};
use crate::matrix_relations::{DepartureAction, MatrixRelations};
use crate::objects::{self, TreeContext, TreeSelectRequest};
use crate::outline::OutlineVersionInspector;
use crate::workspace::runtime_providers::LayoutRuntimeHandle;
use crate::workspace::selection_handlers::tree_select_to_ui;
use boardstudio_application::SelectionMode;
use boardstudio_model::model::ProjectDoc;
use boardstudio_web_ui_model::{
    Workspace, finding_navigation::layout_finding_return_is_current, state::LayoutOwnerIdentity,
    tree, use_app_store,
};
use boardstudio_web_ui_shared::{
    findings_inspector::FindingNavigator,
    inspector_primitives::{
        DisclosureCard, RelationCard, RelationLine, ScopeBreadcrumb, ScopeCrumb, SectionHeading,
        StatusBadgeTone,
    },
    keyboard::stop_space_pan,
    ui::button::{Button, ButtonVariant},
    workbench_actions::WorkbenchActions,
};
use dioxus::prelude::*;
use std::rc::Rc;

use super::view::{
    LayoutView, MatrixRelationshipEscape, matrix_relationship_escape_target_is_current,
};

#[derive(Clone)]
pub struct LayoutInspectorData(pub Rc<LayoutView>);

impl PartialEq for LayoutInspectorData {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

fn build_layout_scope_crumbs(
    document: &ProjectDoc,
    board_id: &str,
    selected: Option<&TreeContext>,
) -> Vec<(ScopeCrumb, TreeContext)> {
    let board_ctx = TreeContext::Board {
        board_id: board_id.to_owned(),
    };
    let Some(selected) = selected else {
        return vec![(
            ScopeCrumb {
                id: "board".to_owned(),
                label: "Board".to_owned(),
                current: true,
            },
            board_ctx,
        )];
    };
    let mut entries: Vec<(String, String, TreeContext)> =
        vec![("board".to_owned(), "Board".to_owned(), board_ctx.clone())];
    let push_half_and_matrix = |entries: &mut Vec<(String, String, TreeContext)>,
                                matrix_id: &str| {
        if let Some(layout) = document
            .layouts
            .iter()
            .find(|l| l.board_id == board_id && l.matrix_ids.iter().any(|id| id == matrix_id))
        {
            entries.push((
                format!("half:{}", layout.id),
                layout.name.clone(),
                TreeContext::LayoutGroup {
                    board_id: board_id.to_owned(),
                    layout_ids: vec![layout.id.clone()],
                },
            ));
        }
        let matrix_label = document
            .matrices
            .iter()
            .find(|m| m.id == matrix_id)
            .map(|m| {
                m.name
                    .clone()
                    .unwrap_or_else(|| format!("Matrix {}×{}", m.rows, m.columns))
            })
            .unwrap_or_else(|| matrix_id.to_owned());
        entries.push((
            format!("matrix:{matrix_id}"),
            matrix_label,
            TreeContext::Matrix {
                matrix_id: matrix_id.to_owned(),
            },
        ));
    };
    match selected {
        TreeContext::Board { .. } => {}
        TreeContext::Outline { .. } | TreeContext::OutlineVersion { .. } => {
            entries.push((
                "outline".to_owned(),
                "Board outline".to_owned(),
                TreeContext::Outline {
                    board_id: board_id.to_owned(),
                },
            ));
        }
        TreeContext::LayoutGroup { layout_ids, .. } => {
            let label = layout_ids
                .first()
                .and_then(|id| document.layouts.iter().find(|l| &l.id == id))
                .map(|l| l.name.clone())
                .unwrap_or_else(|| "Half".to_owned());
            entries.push(("half".to_owned(), label, selected.clone()));
        }
        TreeContext::Matrix { matrix_id } => {
            push_half_and_matrix(&mut entries, matrix_id);
        }
        TreeContext::Row { matrix_id, row } => {
            push_half_and_matrix(&mut entries, matrix_id);
            entries.push((
                format!("row:{matrix_id}:{row}"),
                format!("Row {}", row + 1),
                selected.clone(),
            ));
        }
        TreeContext::Column { matrix_id, column } => {
            push_half_and_matrix(&mut entries, matrix_id);
            entries.push((
                format!("col:{matrix_id}:{column}"),
                format!("Col {}", column + 1),
                selected.clone(),
            ));
        }
        TreeContext::Key {
            matrix_id,
            row,
            column,
        } => {
            push_half_and_matrix(&mut entries, matrix_id);
            entries.push((
                format!("col:{matrix_id}:{column}"),
                format!("Col {}", column + 1),
                TreeContext::Column {
                    matrix_id: matrix_id.clone(),
                    column: *column,
                },
            ));
            entries.push((
                format!("key:{matrix_id}:{row}:{column}"),
                format!("R{} C{}", row + 1, column + 1),
                selected.clone(),
            ));
        }
        TreeContext::Component {
            part_id, matrix_id, ..
        } => {
            if let Some(matrix_id) = matrix_id {
                push_half_and_matrix(&mut entries, matrix_id);
            } else if let Some(part_id) = part_id
                && let Some(layout) = document
                    .layouts
                    .iter()
                    .find(|l| l.board_id == board_id && l.part_ids.contains(part_id))
            {
                entries.push((
                    format!("half:{}", layout.id),
                    layout.name.clone(),
                    TreeContext::LayoutGroup {
                        board_id: board_id.to_owned(),
                        layout_ids: vec![layout.id.clone()],
                    },
                ));
            }
            let part_label = part_id
                .as_deref()
                .and_then(|id| document.parts.iter().find(|p| p.id == id))
                .map(|p| {
                    if p.reference.is_empty() {
                        p.id.clone()
                    } else {
                        p.reference.clone()
                    }
                })
                .unwrap_or_else(|| "Part".to_owned());
            entries.push((
                format!("part:{}", part_id.as_deref().unwrap_or("selected")),
                part_label,
                selected.clone(),
            ));
        }
        _ => {}
    }
    let last_index = entries.len().saturating_sub(1);
    entries
        .into_iter()
        .enumerate()
        .map(|(index, (id, label, ctx))| {
            (
                ScopeCrumb {
                    id,
                    label,
                    current: index == last_index,
                },
                ctx,
            )
        })
        .collect()
}

#[component]
pub fn LayoutInspector(
    data: LayoutInspectorData,
    #[props(default)] on_browse_parts: Option<EventHandler<()>>,
    on_edit_outline: EventHandler<()>,
) -> Element {
    let store = use_app_store();
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let actions = try_use_context::<WorkbenchActions>();
    let ctx = &data.0;
    let layout_state = bundle.layout_state;
    let interaction = bundle.input.interaction();
    let matrix_relationship_escape_target = use_signal(|| None::<TreeSelectRequest>);
    let component_owner = ctx
        .component_inspector
        .as_ref()
        .map(|view| view.owner.clone());
    let board_inspector_visible = ctx.board_inspector_projection.is_some();
    let observed_relationship_target = matrix_relationship_escape_target().filter(|target_value| {
        !board_inspector_visible
            && component_owner.as_ref().is_none_or(|owner| {
                matrix_relationship_escape_target_is_current(target_value, owner)
            })
    });

    let findings_nav = try_use_context::<FindingNavigator>();
    let runtime = store.runtime();
    let model = runtime.model();
    let current_scope = runtime.scope();
    let owner = LayoutOwnerIdentity {
        scope: current_scope.clone(),
        token: model.accepted.as_ref().map(|s| s.token),
        revision: model.accepted.as_ref().map(|s| s.document.revision),
        workspace: Workspace::Layout,
    };
    let selected_tree_context = &ctx.selection.selected_tree_context;
    let relation_scope = selected_tree_context
        .as_ref()
        .map(|selected| selected.scope.clone())
        .or(current_scope);
    let on_select_context = actions.map(|a| a.select_tree).unwrap_or_default();
    let mut return_target = matrix_relationship_escape_target;
    let on_matrix_relationship_escape = use_callback(move |request: TreeSelectRequest| {
        return_target.set(None);
        on_select_context.call(tree_select_to_ui(request));
    });
    let relation_handler = |track_escape: bool| {
        let runtime = runtime.clone();
        let relation_scope = relation_scope.clone();
        let mut relation_escape_target = matrix_relationship_escape_target;
        move |context: TreeContext| {
            let Some(scope) = relation_scope.clone() else {
                return;
            };
            let request = TreeSelectRequest {
                scope,
                context,
                mode: SelectionMode::Replace,
                outline_action: None,
            };
            let Some(request) = relation_target_request(&runtime, request) else {
                return;
            };
            if track_escape && matches!(request.context, TreeContext::Component { .. }) {
                relation_escape_target.set(Some(request.clone()));
            }
            on_select_context.call(tree_select_to_ui(request));
        }
    };
    let on_navigate_relation = use_callback(relation_handler(true));
    let on_open_relation_context = use_callback(relation_handler(false));
    let matrix_transform_inspector = &bundle.matrix_transform_inspector;
    let on_pick_splay_origin = {
        let mut pending = layout_state.pending_splay_origin_pick();
        let controller = matrix_transform_inspector.clone();
        use_callback(move |()| {
            let Some(projection) = controller.projection() else {
                return;
            };
            if matches!(&projection.owner.context, TreeContext::Column { .. })
                && controller.editable()
                && interaction.switch_pick(CanvasMode::PickingSplayOrigin)
            {
                pending.set(Some(projection.owner));
                interaction.on_cancel(move || {
                    let mut pending = pending;
                    pending.set(None);
                });
            }
        })
    };
    let on_pick_anchor = {
        let mut pending = layout_state.pending_anchor_pick();
        let controller = matrix_transform_inspector.clone();
        use_callback(move |()| {
            let Some(projection) = controller.projection() else {
                return;
            };
            if matches!(&projection.owner.context, TreeContext::Matrix { .. })
                && controller.editable()
                && interaction.switch_pick(CanvasMode::PickingMatrixAnchor)
            {
                controller.clear_aggregate_pick();
                pending.set(Some(projection.owner));
                let controller = controller.clone();
                interaction.on_cancel(move || {
                    let mut pending = pending;
                    controller.clear_aggregate_pick();
                    pending.set(None);
                });
            }
        })
    };
    let anchor_pick_pending = layout_state.pending_anchor_pick()().is_some();
    let on_cancel_anchor_pick = {
        let mut pending = layout_state.pending_anchor_pick();
        let controller = matrix_transform_inspector.clone();
        use_callback(move |()| {
            interaction.end(CanvasMode::PickingMatrixAnchor);
            controller.clear_aggregate_pick();
            pending.set(None);
        })
    };
    let matrix_relations: Option<MatrixRelations> =
        matrix_context_relations(&model, selected_tree_context.as_ref());
    let findings_return_available = findings_nav.as_ref().is_some_and(|nav| {
        (nav.return_target)().as_ref().is_some_and(|target| {
            layout_finding_return_is_current(&model, &owner, selected_tree_context.as_ref(), target)
        })
    });

    let crumb_entries: Vec<(ScopeCrumb, TreeContext)> = model
        .accepted
        .as_ref()
        .map(|snap| {
            build_layout_scope_crumbs(
                &snap.document,
                &model.active_board_id,
                selected_tree_context.as_ref().map(|s| &s.context),
            )
        })
        .unwrap_or_default();
    let crumbs: Vec<ScopeCrumb> = crumb_entries.iter().map(|(c, _)| c.clone()).collect();
    let on_select_crumb = {
        let relation_scope = relation_scope.clone();
        let crumb_targets: Vec<(String, TreeContext)> = crumb_entries
            .into_iter()
            .map(|(crumb, ctx)| (crumb.id, ctx))
            .collect();
        use_callback(move |crumb_id: String| {
            let Some(scope) = relation_scope.clone() else {
                return;
            };
            let Some((_, target)) = crumb_targets.iter().find(|(id, _)| *id == crumb_id) else {
                return;
            };
            on_select_context.call(tree_select_to_ui(TreeSelectRequest {
                scope,
                context: target.clone(),
                mode: SelectionMode::Replace,
                outline_action: None,
            }));
        })
    };

    let mut departure_error = use_signal(|| None::<(u64, String)>);
    let relation_owner = crate::use_owner_generation(selected_tree_context);
    let on_reset_departure = {
        let controller = matrix_transform_inspector.clone();
        use_callback(move |()| {
            departure_error.set(
                controller
                    .run_departure(DepartureAction::Reset)
                    .and_then(Result::err)
                    .map(|msg| (relation_owner, msg)),
            );
        })
    };
    let matrix_inspector_active = bundle.matrix_inspector.is_active();
    let inline_relations_slot = matrix_relations.as_ref().map(|relations| {
        let mut rows: Vec<_> = relations
            .structure
            .iter()
            .filter(|item| {
                !item.value.is_empty() && !(matrix_inspector_active && item.label == "Linked half")
            })
            .enumerate()
            .map(|(index, item)| {
                let on_select = if item.opens_editor {
                    on_open_relation_context
                } else {
                    on_navigate_relation
                };
                rsx! {
                    LayoutStructureRelationLine {
                        key: "rel-struct-{index}",
                        label: item.label.clone(),
                        value: item.value.clone(),
                        target: item.target.clone(),
                        on_select,
                    }
                }
            })
            .collect();
        let can_reset = matrix_transform_inspector
            .departure_control(DepartureAction::Reset)
            .is_some_and(|control| !control.disabled);
        rows.extend(relations.departures.iter().enumerate().map(|(index, dep)| {
            let reset_available = can_reset && dep.actions.contains(&DepartureAction::Reset);
            rsx! {
                RelationLine {
                    key: "rel-dep-{index}",
                    label: dep.parameter.clone(),
                    value: dep.value.clone(),
                    action_label: reset_available.then(|| "Reset".to_owned()),
                    on_action: reset_available.then_some(on_reset_departure),
                }
            }
        }));
        let overflow = rows.split_off(rows.len().min(4));
        let visible_error = departure_error()
            .filter(|(owner, _)| *owner == relation_owner)
            .map(|(_, msg)| msg);
        rsx! {
            section { class: "od-panel-section",
                SectionHeading { title: "Placement & relations".to_owned() }
                RelationCard { {rows.into_iter()} }
                if !overflow.is_empty() {
                    DisclosureCard { title: format!("More relations ({})", overflow.len()), default_open: false,
                        RelationCard { {overflow.into_iter()} }
                    }
                }
                if let Some(message) = visible_error {
                    p { role: "alert", class: "text-xs text-destructive", "{message}" }
                }
            }
        }
    });

    let show_matrix_controls =
        bundle.outline_inspector.is_none() && ctx.component_inspector.is_none();
    let show_matrix_inspector = show_matrix_controls && matrix_inspector_active;
    let show_matrix_transform = show_matrix_controls && matrix_transform_inspector.is_active();
    let key_size_slot = ctx.key_size.projection.is_some().then(|| {
        rsx! { objects::KeySizeControls { state: ctx.key_size.clone() } }
    });
    let matrix_transform_el = show_matrix_transform.then(|| {
        rsx! {
            objects::MatrixTransformInspector {
                controller: matrix_transform_inspector.clone(),
                on_pick_splay_origin,
                on_pick_anchor,
                anchor_pick_pending,
                on_cancel_anchor_pick,
                on_navigate_anchor_part: on_open_relation_context,
                key_size_slot: if show_matrix_inspector { None } else { key_size_slot.clone() },
                relations_slot: inline_relations_slot,
            }
        }
    });

    let layout_group_summary: Option<Element> = selected_tree_context.as_ref().and_then(|sel| {
        let TreeContext::LayoutGroup {
            board_id,
            layout_ids,
        } = &sel.context
        else {
            return None;
        };
        let snapshot = model.accepted.as_ref()?;
        let document = store.resolved_document_or(snapshot);
        let layouts: Vec<_> = document
            .layouts
            .iter()
            .filter(|l| l.board_id == *board_id && layout_ids.contains(&l.id))
            .collect();
        if layouts.is_empty() {
            return None;
        }
        let heading = if layouts.len() == 1 {
            layouts[0].name.clone()
        } else {
            "Split half".to_owned()
        };
        let partner_name = layouts.iter().find_map(|active| {
            boardstudio_web_layout_core::mirror_links::partner_layout(&document.layouts, active)
                .map(|p| p.name.clone())
        });
        let matrix_rows: Vec<(String, String, String)> = layouts
            .iter()
            .flat_map(|l| l.matrix_ids.iter())
            .filter_map(|matrix_id| {
                let m = document.matrices.iter().find(|m| m.id == *matrix_id)?;
                let label = m
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("Matrix {}×{}", m.rows, m.columns));
                let meta = format!("{}×{} · {} keys", m.rows, m.columns, tree::matrix_key_count(m));
                Some((m.id.clone(), label, meta))
            })
            .collect();
        let part_rows: Vec<(String, String, String)> = layouts
            .iter()
            .flat_map(|l| l.part_ids.iter())
            .filter_map(|part_id| {
                let p = document.parts.iter().find(|p| p.id == *part_id)?;
                let label = if p.reference.is_empty() {
                    p.id.clone()
                } else {
                    p.reference.clone()
                };
                let def_name = document
                    .definitions
                    .iter()
                    .find(|d| d.id == p.definition_id)
                    .map(|d| d.name.clone())
                    .unwrap_or_default();
                Some((p.id.clone(), label, def_name))
            })
            .collect();
        let scope_for_select = sel.scope.clone();
        Some(rsx! {
            section { class: "od-panel-section",
                SectionHeading {
                    title: heading,
                    badge: if partner_name.is_some() { "Linked".to_owned() } else { format!("{} matrices", matrix_rows.len()) },
                    badge_tone: if partner_name.is_some() { StatusBadgeTone::Ready } else { StatusBadgeTone::Neutral },
                }
                if !matrix_rows.is_empty() {
                    div { class: "grid gap-0.5",
                        for (matrix_id, label, meta) in matrix_rows {
                            {
                                let scope_click = scope_for_select.clone();
                                let id_click = matrix_id.clone();
                                rsx! {
                                    button {
                                        key: "half-matrix-{matrix_id}",
                                        r#type: "button",
                                        class: "objects-tree-item",
                                        onclick: move |_| {
                                            on_select_context.call(tree_select_to_ui(TreeSelectRequest {
                                                scope: scope_click.clone(),
                                                context: TreeContext::Matrix { matrix_id: id_click.clone() },
                                                mode: SelectionMode::Replace,
                                                outline_action: None,
                                            }));
                                        },
                                        span { class: "objects-tree-label", "{label}" }
                                        span { class: "objects-tree-meta", "{meta}" }
                                    }
                                }
                            }
                        }
                    }
                }
                if !part_rows.is_empty() {
                    div { class: "grid gap-0.5",
                        for (part_id, label, meta) in part_rows {
                            {
                                let scope_click = scope_for_select.clone();
                                let id_click = part_id.clone();
                                rsx! {
                                    button {
                                        key: "half-part-{part_id}",
                                        r#type: "button",
                                        class: "objects-tree-item",
                                        onclick: move |_| {
                                            on_select_context.call(tree_select_to_ui(TreeSelectRequest {
                                                scope: scope_click.clone(),
                                                context: TreeContext::Component {
                                                    part_id: Some(id_click.clone()),
                                                    matrix_id: None,
                                                    row: None,
                                                    column: None,
                                                    assembly_id: None,
                                                },
                                                mode: SelectionMode::Replace,
                                                outline_action: None,
                                            }));
                                        },
                                        span { class: "objects-tree-label", "{label}" }
                                        span { class: "objects-tree-meta", "{meta}" }
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(partner) = partner_name {
                    RelationCard {
                        RelationLine {
                            label: "Mirror link".to_owned(),
                            value: format!("Linked to {partner}"),
                        }
                    }
                }
            }
        })
    });

    rsx! {
        SelectedKeysActions {}
        MatrixRelationshipEscape {
            target: observed_relationship_target,
            component_owner,
            on_escape: on_matrix_relationship_escape,
        }
        div { class: "od-panel-stack",
            if findings_return_available {
                if let Some(findings_nav) = findings_nav.clone() {
                    div { class: "mb-2 flex items-center gap-2 text-sm text-muted-foreground",
                        onkeydown: stop_space_pan,
                        Button {
                            variant: ButtonVariant::Secondary,
                            class: "max-[760px]:min-h-control-touch",
                            id: "m1-layout-findings-back-to-selection",
                            button_type: "button",
                            onclick: move |_| findings_nav.return_from_layout_finding(),
                            "Back to selection"
                        }
                    }
                }
            }
            if !crumbs.is_empty() {
                ScopeBreadcrumb {
                    aria_label: "Selection scope".to_owned(),
                    crumbs,
                    on_select: on_select_crumb,
                }
            }
            if let Some(outline) = bundle.outline_inspector.clone() {
                div { class: "-mx-4",
                    OutlineVersionInspector { outline }
                }
            } else if let Some(view) = ctx.component_inspector.clone() {
                inspector::LayoutComponentInspector {
                    view,
                    on_action: ctx.on_component_inspector_action,
                    on_browse_parts,
                }
            } else if show_matrix_inspector {
                objects::MatrixInspector {
                    matrix: bundle.matrix_inspector.clone(),
                    transform_slot: matrix_transform_el,
                    key_size_slot: key_size_slot.clone(),
                }
            } else if let Some(transform_el) = matrix_transform_el {
                {transform_el}
            } else if let Some(half_el) = layout_group_summary {
                {half_el}
            } else if ctx.board_inspector_projection.is_some() {
                board_inspector::BoardInspector {
                    state: ctx.board_inspector.clone(),
                    on_edit_outline: Some(on_edit_outline),
                }
            } else if ctx.show_position_inspector {
                boardstudio_web_ui_shared::position_inspector::PositionInspector {}
            }
            if !show_matrix_inspector && !show_matrix_transform {
                {key_size_slot}
            }
            if let Some(projection) = ctx.companion_placement.clone() {
                inspector::CompanionPlacementInspector {
                    projection,
                    on_apply: ctx.on_companion_placement_action,
                }
            }
        }
    }
}

#[component]
fn LayoutStructureRelationLine(
    label: String,
    value: String,
    target: Option<TreeContext>,
    on_select: EventHandler<TreeContext>,
) -> Element {
    let has_target = target.is_some();
    let select = use_callback(move |()| {
        if let Some(target) = target.clone() {
            on_select.call(target);
        }
    });
    rsx! {
        RelationLine {
            label,
            value,
            action_label: has_target.then(|| "Select".to_owned()),
            on_action: has_target.then_some(select),
        }
    }
}
