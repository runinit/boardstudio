//! The Layout workspace Inspector panel: scope crumbs, relationship lines,
//! and the full inspector body.

//! Layout vertical-slice workspace root, Objects dock, Inspector, toolbar, and status footer.

use crate::board_inspector::{self};
use crate::canvas_interaction::CanvasMode;
use crate::inspector::{self};
use crate::layout_key_selection_actions::SelectedKeysActions;
use crate::layout_matrix_relations::{matrix_context_relations, relation_target_request};
use crate::matrix_relations::DepartureAction;
use crate::objects::{self, ScopedTreeContext, TreeContext, TreeSelectRequest};
use crate::outline::OutlineVersionInspector;
use crate::runtime::Runtime;
use crate::workspace::runtime_providers::{LayoutRuntimeBundle, LayoutRuntimeHandle};
use crate::workspace::selection_handlers::tree_select_to_ui;
use boardstudio_application::{ReadModel, Scope, SelectionMode};
use boardstudio_model::model::ProjectDoc;
use boardstudio_web_ui_model::{
    Workspace, finding_navigation::layout_finding_return_is_current,
    tree::TreeSelectRequest as UiTreeSelectRequest, use_app_store,
};
use boardstudio_web_ui_shared::{
    findings_inspector::FindingNavigator,
    inspector_primitives::{ScopeBreadcrumb, ScopeCrumb},
    keyboard::stop_space_pan,
    ui::button::{Button, ButtonVariant},
    workbench_actions::WorkbenchActions,
};
use dioxus::prelude::*;
use std::rc::Rc;

use super::types::{
    LayoutView, MatrixRelationshipEscape, matrix_relationship_escape_target_is_current,
};

mod sections;

use sections::{LayoutGroupSummary, LayoutGroupSummaryView, LayoutMatrixSection};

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

/// A `Replace` tree selection of `context` in `scope`, in the shared UI request shape.
fn replace_selection(scope: Scope, context: TreeContext) -> UiTreeSelectRequest {
    tree_select_to_ui(TreeSelectRequest {
        scope,
        context,
        mode: SelectionMode::Replace,
        outline_action: None,
    })
}

/// Scope crumbs for the Inspector header, paired with the tree context each crumb selects.
fn inspector_crumbs(
    model: &ReadModel,
    selected: Option<&ScopedTreeContext>,
) -> Vec<(ScopeCrumb, TreeContext)> {
    model
        .accepted
        .as_ref()
        .map(|snap| {
            build_layout_scope_crumbs(
                &snap.document,
                &model.active_board_id,
                selected.map(|s| &s.context),
            )
        })
        .unwrap_or_default()
}

/// Relation navigation and canvas-pick callbacks the Inspector hands to its sections.
#[derive(Clone, Copy, PartialEq)]
struct InspectorRelationActions {
    on_matrix_relationship_escape: EventHandler<TreeSelectRequest>,
    /// Selects a relation target and remembers a component target as the escape return point.
    on_navigate_relation: EventHandler<TreeContext>,
    /// Selects a relation target that opens its own editor; no escape tracking.
    on_open_relation_context: EventHandler<TreeContext>,
    on_pick_splay_origin: EventHandler<()>,
    on_pick_anchor: EventHandler<()>,
    on_cancel_anchor_pick: EventHandler<()>,
}

fn use_inspector_relation_actions(
    runtime: Rc<Runtime>,
    relation_scope: Option<Scope>,
    on_select_context: EventHandler<UiTreeSelectRequest>,
    escape_target: Signal<Option<TreeSelectRequest>>,
    bundle: &LayoutRuntimeBundle,
) -> InspectorRelationActions {
    let layout_state = bundle.layout_state;
    let interaction = bundle.input.interaction();
    let controller = &bundle.matrix_transform_inspector;
    let mut return_target = escape_target;
    let on_matrix_relationship_escape = use_callback(move |request: TreeSelectRequest| {
        return_target.set(None);
        on_select_context.call(tree_select_to_ui(request));
    });
    let relation_handler = |track_escape: bool| {
        let runtime = runtime.clone();
        let relation_scope = relation_scope.clone();
        let mut escape_target = escape_target;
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
                escape_target.set(Some(request.clone()));
            }
            on_select_context.call(tree_select_to_ui(request));
        }
    };
    let on_navigate_relation = use_callback(relation_handler(true));
    let on_open_relation_context = use_callback(relation_handler(false));
    let on_pick_splay_origin = {
        let mut pending = layout_state.pending_splay_origin_pick();
        let controller = controller.clone();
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
        let controller = controller.clone();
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
    let on_cancel_anchor_pick = {
        let mut pending = layout_state.pending_anchor_pick();
        let controller = controller.clone();
        use_callback(move |()| {
            interaction.end(CanvasMode::PickingMatrixAnchor);
            controller.clear_aggregate_pick();
            pending.set(None);
        })
    };
    InspectorRelationActions {
        on_matrix_relationship_escape,
        on_navigate_relation,
        on_open_relation_context,
        on_pick_splay_origin,
        on_pick_anchor,
        on_cancel_anchor_pick,
    }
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
    let selected_tree_context = &ctx.selection.selected_tree_context;
    let relation_scope = selected_tree_context
        .as_ref()
        .map(|selected| selected.scope.clone())
        .or_else(|| runtime.scope());
    let on_select_context = actions.map(|a| a.select_tree).unwrap_or_default();
    let relation_actions = use_inspector_relation_actions(
        runtime.clone(),
        relation_scope.clone(),
        on_select_context,
        matrix_relationship_escape_target,
        &bundle,
    );
    let matrix_transform_inspector = &bundle.matrix_transform_inspector;
    let anchor_pick_pending = bundle.layout_state.pending_anchor_pick()().is_some();
    let findings_return_available = findings_nav.as_ref().is_some_and(|nav| {
        (nav.return_target)().as_ref().is_some_and(|target| {
            runtime.with_model(|model| {
                let owner = boardstudio_web_ui_model::selection::workspace_owner(
                    runtime.scope(),
                    model.accepted.as_ref(),
                    Workspace::Layout,
                );
                layout_finding_return_is_current(
                    model,
                    &owner,
                    selected_tree_context.as_ref(),
                    target,
                )
            })
        })
    });

    let (crumbs, crumb_targets): (Vec<ScopeCrumb>, Vec<(String, TreeContext)>) = runtime
        .with_model(|model| inspector_crumbs(model, selected_tree_context.as_ref()))
        .into_iter()
        .map(|(crumb, target)| {
            let id = crumb.id.clone();
            (crumb, (id, target))
        })
        .unzip();
    let on_select_crumb = {
        let relation_scope = relation_scope.clone();
        use_callback(move |crumb_id: String| {
            let Some(scope) = relation_scope.clone() else {
                return;
            };
            let Some((_, target)) = crumb_targets.iter().find(|(id, _)| *id == crumb_id) else {
                return;
            };
            on_select_context.call(replace_selection(scope, target.clone()));
        })
    };

    let show_matrix_controls =
        bundle.outline_inspector.is_none() && ctx.component_inspector.is_none();
    let show_matrix_inspector = show_matrix_controls && bundle.matrix_inspector.is_active();
    let show_matrix_transform = show_matrix_controls && matrix_transform_inspector.is_active();
    let key_size_slot = ctx.key_size.projection.is_some().then(|| {
        rsx! { objects::KeySizeControls { state: ctx.key_size.clone() } }
    });
    let matrix_relations = show_matrix_transform
        .then(|| {
            runtime
                .with_model(|model| matrix_context_relations(model, selected_tree_context.as_ref()))
        })
        .flatten();
    // Read here, not in the memoized section: `departure_control` reads the
    // runtime model non-reactively, so it must follow this panel's renders.
    let can_reset_departure = matrix_relations.is_some()
        && matrix_transform_inspector
            .departure_control(DepartureAction::Reset)
            .is_some_and(|control| !control.disabled);

    let layout_group_summary = selected_tree_context.as_ref().and_then(|sel| {
        let TreeContext::LayoutGroup {
            board_id,
            layout_ids,
        } = &sel.context
        else {
            return None;
        };
        let document = store.resolved_document_or(&store.accepted_snapshot()?);
        LayoutGroupSummaryView::new(&document, board_id, layout_ids)
            .map(|summary| (summary, sel.scope.clone()))
    });

    rsx! {
        SelectedKeysActions {}
        MatrixRelationshipEscape {
            target: observed_relationship_target,
            component_owner,
            on_escape: relation_actions.on_matrix_relationship_escape,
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
                OutlineVersionInspector { outline }
            } else if let Some(view) = ctx.component_inspector.clone() {
                inspector::LayoutComponentInspector {
                    view,
                    on_action: ctx.on_component_inspector_action,
                    on_browse_parts,
                }
            } else if show_matrix_inspector || show_matrix_transform {
                LayoutMatrixSection {
                    matrix: bundle.matrix_inspector.clone(),
                    controller: matrix_transform_inspector.clone(),
                    show_inspector: show_matrix_inspector,
                    show_transform: show_matrix_transform,
                    relations: matrix_relations,
                    relation_owner: selected_tree_context.clone(),
                    can_reset_departure,
                    anchor_pick_pending,
                    actions: relation_actions,
                    key_size_slot: key_size_slot.clone(),
                }
            } else if let Some((summary, scope)) = layout_group_summary {
                LayoutGroupSummary { summary, scope, on_select: on_select_context }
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
