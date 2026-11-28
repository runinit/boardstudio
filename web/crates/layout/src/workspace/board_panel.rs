//! The Layout workspace Board (Objects) panel.

//! Layout vertical-slice workspace root, Objects dock, Inspector, toolbar, and status footer.

use crate::objects::{TreeContext, TreeSelectRequest, publish_layout_target};
use crate::workspace::runtime_providers::LayoutRuntimeHandle;
use crate::workspace::selection_handlers::tree_select_to_ui;
use boardstudio_application::Scope;
use boardstudio_model::model::{CornerStyle, Operation, OutlineFeature};
use boardstudio_web_ui_model::{selection::SelectionAdapter, tree, use_app_store};
use boardstudio_web_ui_shared::{
    inspector_primitives::{KeyValueRow, SectionHeading, StatusBadgeTone, SummaryCard},
    objects_tree::SharedObjectsTree,
    ui::button::{Button, ButtonVariant},
    workbench_actions::WorkbenchActions,
};
use dioxus::prelude::*;
use std::collections::{BTreeSet, HashSet};

#[component]
pub fn LayoutBoardPanel(scope: Scope, on_edit_outline: EventHandler<()>) -> Element {
    let store = use_app_store();
    let adapter = use_context::<SelectionAdapter>();
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let actions = try_use_context::<WorkbenchActions>();
    let runtime = store.runtime();
    let pair_created = bundle.pair_created_selection;
    let on_toggle_extra = {
        let mut pair_created = pair_created;
        let scope = scope.clone();
        use_callback(move |()| {
            if pair_created
                .peek()
                .as_ref()
                .is_some_and(|created| created.scope.board_location_eq(&scope))
            {
                pair_created.set(None);
            }
        })
    };
    let on_select = {
        let runtime = runtime.clone();
        let select_tree = actions.map(|a| a.select_tree);
        use_callback(move |req: tree::TreeSelectRequest| {
            let outline_action = req.activate_outline.and_then(|activation| {
                let model = runtime.model();
                let snapshot = model.accepted.as_ref()?;
                if snapshot.token != activation.token
                    || snapshot.document.revision != activation.revision
                {
                    return None;
                }
                crate::outline_lifecycle::OutlineAction::for_tree(
                    snapshot,
                    &req.scope,
                    req.scope.scope_epoch,
                    &req.context,
                )
            });
            if let Some(select_tree) = select_tree {
                select_tree.call(tree_select_to_ui(TreeSelectRequest {
                    scope: req.scope,
                    context: req.context,
                    mode: req.mode,
                    outline_action,
                }));
            }
        })
    };
    let on_row_selected = {
        let runtime = runtime.clone();
        let layout_target = bundle.layout_target;
        use_callback(move |(scope, context): (Scope, TreeContext)| {
            publish_layout_target(&runtime, Some(layout_target), &scope, &context);
        })
    };
    let Some(snapshot) = store.accepted_snapshot() else {
        return rsx! {};
    };
    let document = store.resolved_document_or(&snapshot);
    let board = document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id);
    let board_name = board
        .map(|b| b.name.clone())
        .unwrap_or_else(|| "Board".to_owned());
    let board_part_ids: HashSet<_> = board
        .into_iter()
        .flat_map(|b| b.part_ids.iter().map(String::as_str))
        .collect();
    let visible_matrices = tree::visible_matrices(&document, &scope.board_id, &board_part_ids);
    let key_count: u64 = visible_matrices
        .into_iter()
        .map(tree::matrix_key_count)
        .sum();
    let layout_count = document
        .layouts
        .iter()
        .filter(|layout| layout.board_id == scope.board_id)
        .count();
    let summary_badge = if layout_count > 1 {
        format!("{key_count} keys · Split")
    } else {
        format!("{key_count} keys")
    };
    let board_outline = document
        .board_outlines
        .iter()
        .find(|entry| entry.board_id == scope.board_id);
    let active_version = board_outline.and_then(|entry| {
        entry
            .active_version_id
            .as_ref()
            .and_then(|id| entry.versions.iter().find(|v| v.id == *id))
    });
    let is_custom_outline = active_version.is_some();
    let mode_label = if is_custom_outline {
        "Custom"
    } else {
        "Auto-fit"
    };
    let active_features: Vec<&OutlineFeature> = if let Some(version) = active_version {
        version.geometry.features.iter().collect()
    } else {
        board
            .into_iter()
            .flat_map(|b| b.outline_ids.iter())
            .filter_map(|id| document.outline.iter().find(|f| f.id() == id.as_str()))
            .collect()
    };
    let outline_padding = active_features
        .iter()
        .find_map(|feature| match feature {
            OutlineFeature::PartEnvelope { margin, .. } => Some(*margin),
            _ => None,
        })
        .map_or_else(|| "—".to_owned(), |margin| format!("{margin:.1} mm"));
    let radius_mm = active_version
        .map(|v| &v.geometry.settings)
        .or_else(|| {
            board_outline
                .and_then(|entry| entry.generated_last_valid.as_ref())
                .map(|snap| &snap.settings)
        })
        .map_or(0.0, |settings| match settings.corners {
            CornerStyle::Sharp => 0.0,
            CornerStyle::Fillet | CornerStyle::Chamfer => settings.size,
        });
    let outline_subtitle =
        format!("{mode_label} · {outline_padding} pad · {radius_mm:.1} mm radius");
    let cutouts: Vec<(String, String)> = active_features
        .iter()
        .enumerate()
        .filter_map(|(index, feature)| match feature {
            OutlineFeature::Rect {
                size, operation, ..
            } => Some((
                match operation {
                    Operation::Add => format!("Rectangle addition {}", index + 1),
                    Operation::Subtract => format!("Cutout {}", index + 1),
                },
                format!("{:.1} × {:.1} mm", size.x, size.y),
            )),
            OutlineFeature::Polygon {
                points, operation, ..
            } => Some((
                match operation {
                    Operation::Add => format!("Polygon addition {}", index + 1),
                    Operation::Subtract => format!("Cutout {}", index + 1),
                },
                format!("{} pts", points.len()),
            )),
            OutlineFeature::PartEnvelope { .. } => None,
        })
        .collect();

    let created_pair = pair_created();
    let extra_expanded = created_pair
        .as_ref()
        .filter(|created| {
            created.scope.session_epoch == snapshot.session_epoch
                && created.scope.document_id == document.id
                && created.scope.board_id == scope.board_id
        })
        .map(|created| {
            BTreeSet::from([
                format!("half:{}", created.left_layout_id),
                format!("half:{}", created.right_layout_id),
                format!("matrix:{}", created.left_matrix_id),
                format!("matrix:{}", created.right_matrix_id),
            ])
        });
    let on_navigate = actions.map(|a| a.navigate).unwrap_or_default();
    let on_nudge = actions.map(|a| a.nudge_tree).unwrap_or_default();
    let outline_selected = adapter
        .selected_context
        .read()
        .as_ref()
        .is_some_and(|sel| matches!(sel.context, TreeContext::Outline { .. }));

    rsx! {
        div { class: "od-panel-stack gap-2",
            SummaryCard {
                title: board_name,
                badge: summary_badge,
                badge_tone: StatusBadgeTone::Ready,
                subtitle: outline_subtitle,
                class: "mb-1".to_owned(),
                div { class: "mt-2 grid gap-2",
                    KeyValueRow { label: "Outline".to_owned(), value: mode_label.to_owned() }
                    Button {
                        variant: ButtonVariant::Secondary,
                        button_type: "button",
                        class: "justify-self-start",
                        onclick: move |_| on_edit_outline.call(()),
                        "Edit outline"
                    }
                }
            }
            section { class: "od-panel-section",
                SharedObjectsTree {
                    selected_context: adapter.selected_context,
                    on_select,
                    on_navigate,
                    on_nudge,
                    header_action: None,
                    top_slot: None,
                    placement_error: bundle.placement_error(),
                    hide_tree: false,
                    extra_expanded,
                    on_toggle_extra: Some(on_toggle_extra),
                    on_row_selected: Some(on_row_selected),
                    title: Some("Assembly & parts"),
                    embedded: true,
                }
            }
            section { class: "od-panel-section",
                SectionHeading { title: "Outlines & cutouts".to_owned() }
                div { class: "grid gap-0.5",
                    button {
                        r#type: "button",
                        class: if outline_selected { "objects-tree-item is-selected" } else { "objects-tree-item" },
                        onclick: move |_| on_edit_outline.call(()),
                        span { class: "objects-tree-glyph",
                            svg {
                                view_box: "0 0 16 16",
                                fill: "none",
                                stroke: "currentColor",
                                stroke_width: "1.3",
                                "aria-hidden": "true",
                                path { d: "M3 3h10v10H3zM6 6h4M6 9h4" }
                            }
                        }
                        span { class: "objects-tree-label", "Board edge" }
                        span { class: "objects-tree-meta", "{mode_label} · {radius_mm:.1} mm radius" }
                    }
                    for (index, (label, meta)) in cutouts.into_iter().enumerate() {
                        button {
                            key: "cutout-{index}",
                            r#type: "button",
                            class: "objects-tree-item pl-4",
                            onclick: move |_| on_edit_outline.call(()),
                            span { class: "objects-tree-glyph",
                                svg {
                                    view_box: "0 0 16 16",
                                    fill: "none",
                                    stroke: "currentColor",
                                    stroke_width: "1.3",
                                    "aria-hidden": "true",
                                    rect { x: "3", y: "4", width: "10", height: "8", rx: "1" }
                                }
                            }
                            span { class: "objects-tree-label", "{label}" }
                            span { class: "objects-tree-meta", "{meta}" }
                        }
                    }
                }
            }
        }
    }
}
