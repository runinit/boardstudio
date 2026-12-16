//! Focused Layout Inspector sections: the matrix inspector/transform section and
//! the layout-group (half) summary, both composed from `inspector_primitives`.

use super::{InspectorRelationActions, replace_selection};
use crate::matrix_relations::{DepartureAction, MatrixRelations};
use crate::objects::TreeContext;
use crate::objects::{self, MatrixInspectorHandle, MatrixTransformController, ScopedTreeContext};
use boardstudio_application::Scope;
use boardstudio_model::model::ProjectDoc;
use boardstudio_web_ui_model::tree::{self, TreeSelectRequest as UiTreeSelectRequest};
use boardstudio_web_ui_shared::inspector_primitives::{
    PanelAccordion, PanelSection, RelationCard, RelationLine, StatusBadgeTone,
};
use dioxus::prelude::*;

/// The matrix inspector and/or matrix transform inspector for the selected
/// matrix context, with the transform's inline "Placement & relations" accordion.
#[component]
pub(super) fn LayoutMatrixSection(
    matrix: MatrixInspectorHandle,
    controller: MatrixTransformController,
    show_inspector: bool,
    show_transform: bool,
    relations: Option<MatrixRelations>,
    /// Selection identity that owns a departure error; a new owner hides it.
    relation_owner: Option<ScopedTreeContext>,
    can_reset_departure: bool,
    anchor_pick_pending: bool,
    actions: InspectorRelationActions,
    key_size_slot: Option<Element>,
) -> Element {
    let mut departure_error = use_signal(|| None::<(u64, String)>);
    let owner_generation = crate::use_owner_generation(&relation_owner);
    let on_reset_departure = {
        let controller = controller.clone();
        use_callback(move |()| {
            departure_error.set(
                controller
                    .run_departure(DepartureAction::Reset)
                    .and_then(Result::err)
                    .map(|msg| (owner_generation, msg)),
            );
        })
    };
    let visible_error = departure_error()
        .filter(|(owner, _)| *owner == owner_generation)
        .map(|(_, msg)| msg);
    let relations_slot = relations.map(|relations| {
        rsx! {
            MatrixRelationsAccordion {
                relations,
                hide_linked_half: show_inspector,
                can_reset_departure,
                error: visible_error,
                on_navigate_relation: actions.on_navigate_relation,
                on_open_relation_context: actions.on_open_relation_context,
                on_reset_departure,
            }
        }
    });
    let transform_el = show_transform.then(|| {
        rsx! {
            objects::MatrixTransformInspector {
                controller,
                on_pick_splay_origin: actions.on_pick_splay_origin,
                on_pick_anchor: actions.on_pick_anchor,
                anchor_pick_pending,
                on_cancel_anchor_pick: actions.on_cancel_anchor_pick,
                on_navigate_anchor_part: actions.on_open_relation_context,
                key_size_slot: if show_inspector { None } else { key_size_slot.clone() },
                relations_slot,
            }
        }
    });
    rsx! {
        if show_inspector {
            objects::MatrixInspector {
                matrix,
                transform_slot: transform_el,
                key_size_slot,
            }
        } else if let Some(transform_el) = transform_el {
            {transform_el}
        }
    }
}

/// Structure relations and resettable departures for the selected matrix context.
#[component]
fn MatrixRelationsAccordion(
    relations: MatrixRelations,
    /// The matrix inspector already shows the linked half.
    hide_linked_half: bool,
    can_reset_departure: bool,
    error: Option<String>,
    on_navigate_relation: EventHandler<TreeContext>,
    on_open_relation_context: EventHandler<TreeContext>,
    on_reset_departure: EventHandler<()>,
) -> Element {
    let mut rows: Vec<Element> = relations
        .structure
        .iter()
        .filter(|item| !item.value.is_empty() && !(hide_linked_half && item.label == "Linked half"))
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
    rows.extend(relations.departures.iter().enumerate().map(|(index, dep)| {
        let reset_available = can_reset_departure && dep.actions.contains(&DepartureAction::Reset);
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
    let total = rows.len();
    rsx! {
        if total > 0 || error.is_some() {
            PanelAccordion {
                title: "Placement & relations".to_owned(),
                badge: (total > 0).then(|| total.to_string()),
                default_open: false,
                if total > 0 {
                    RelationCard { {rows.into_iter()} }
                }
                if let Some(message) = error {
                    p { role: "alert", class: "text-xs text-destructive", "{message}" }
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

/// One selectable member row of a layout-group summary.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct GroupMemberRow {
    pub key: String,
    pub label: String,
    pub meta: String,
    pub target: TreeContext,
}

/// Pure projection of a selected layout group (one half, or a split half).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LayoutGroupSummaryView {
    pub heading: String,
    pub partner_name: Option<String>,
    pub matrices: Vec<GroupMemberRow>,
    pub parts: Vec<GroupMemberRow>,
}

impl LayoutGroupSummaryView {
    /// `None` when none of `layout_ids` belongs to `board_id`.
    pub(super) fn new(
        document: &ProjectDoc,
        board_id: &str,
        layout_ids: &[String],
    ) -> Option<Self> {
        let layouts: Vec<_> = document
            .layouts
            .iter()
            .filter(|l| l.board_id == board_id && layout_ids.contains(&l.id))
            .collect();
        let heading = match layouts.as_slice() {
            [] => return None,
            [single] => single.name.clone(),
            _ => "Split half".to_owned(),
        };
        let partner_name = layouts.iter().find_map(|active| {
            boardstudio_model::mirrored_half::same_board_layout_pair(document, &active.id)
                .map(|(_, partner)| partner.name.clone())
        });
        let matrices = layouts
            .iter()
            .flat_map(|l| l.matrix_ids.iter())
            .filter_map(|matrix_id| {
                let m = document.matrices.iter().find(|m| m.id == *matrix_id)?;
                Some(GroupMemberRow {
                    key: format!("half-matrix-{}", m.id),
                    label: m
                        .name
                        .clone()
                        .unwrap_or_else(|| format!("Matrix {}×{}", m.rows, m.columns)),
                    meta: format!(
                        "{}×{} · {} keys",
                        m.rows,
                        m.columns,
                        tree::matrix_key_count(m)
                    ),
                    target: TreeContext::Matrix {
                        matrix_id: m.id.clone(),
                    },
                })
            })
            .collect();
        let parts = layouts
            .iter()
            .flat_map(|l| l.part_ids.iter())
            .filter_map(|part_id| {
                let p = document.parts.iter().find(|p| p.id == *part_id)?;
                Some(GroupMemberRow {
                    key: format!("half-part-{}", p.id),
                    label: if p.reference.is_empty() {
                        p.id.clone()
                    } else {
                        p.reference.clone()
                    },
                    meta: document
                        .definitions
                        .iter()
                        .find(|d| d.id == p.definition_id)
                        .map(|d| d.name.clone())
                        .unwrap_or_default(),
                    target: TreeContext::Component {
                        part_id: Some(p.id.clone()),
                        matrix_id: None,
                        row: None,
                        column: None,
                        assembly_id: None,
                    },
                })
            })
            .collect();
        Some(Self {
            heading,
            partner_name,
            matrices,
            parts,
        })
    }
}

/// Summary of a selected layout group: member matrices and parts (each selectable)
/// and its mirror link.
#[component]
pub(super) fn LayoutGroupSummary(
    summary: LayoutGroupSummaryView,
    scope: Scope,
    on_select: EventHandler<UiTreeSelectRequest>,
) -> Element {
    let LayoutGroupSummaryView {
        heading,
        partner_name,
        matrices,
        parts,
    } = summary;
    let (badge, badge_tone) = if partner_name.is_some() {
        ("Linked".to_owned(), StatusBadgeTone::Ready)
    } else {
        (
            format!("{} matrices", matrices.len()),
            StatusBadgeTone::Neutral,
        )
    };
    rsx! {
        PanelSection { title: heading, badge, badge_tone,
            if !matrices.is_empty() {
                GroupMemberList { rows: matrices, scope: scope.clone(), on_select }
            }
            if !parts.is_empty() {
                GroupMemberList { rows: parts, scope: scope.clone(), on_select }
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
    }
}

#[component]
fn GroupMemberList(
    rows: Vec<GroupMemberRow>,
    scope: Scope,
    on_select: EventHandler<UiTreeSelectRequest>,
) -> Element {
    rsx! {
        div { class: "grid gap-0.5",
            for row in rows {
                {
                    let scope = scope.clone();
                    let target = row.target;
                    rsx! {
                        button {
                            key: "{row.key}",
                            r#type: "button",
                            class: "objects-tree-item",
                            onclick: move |_| on_select.call(replace_selection(scope.clone(), target.clone())),
                            span { class: "objects-tree-label", "{row.label}" }
                            span { class: "objects-tree-meta", "{row.meta}" }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::Layout;

    fn layout(id: &str, board_id: &str) -> Layout {
        Layout {
            id: id.to_owned(),
            name: format!("Half {id}"),
            board_id: board_id.to_owned(),
            matrix_ids: vec!["missing-matrix".to_owned()],
            part_ids: vec!["missing-part".to_owned()],
            mirror_link: None,
        }
    }

    #[test]
    fn group_summary_projects_only_board_layouts() {
        let mut document = ProjectDoc::empty("doc", "Doc");
        document.layouts = vec![layout("left", "board"), layout("right", "other")];
        let ids = ["left".to_owned(), "right".to_owned()];

        let summary = LayoutGroupSummaryView::new(&document, "board", &ids);

        assert_eq!(
            summary,
            Some(LayoutGroupSummaryView {
                heading: "Half left".to_owned(),
                partner_name: None,
                matrices: vec![],
                parts: vec![],
            })
        );
        assert_eq!(LayoutGroupSummaryView::new(&document, "none", &ids), None);
    }

    #[test]
    fn group_summary_names_a_multi_layout_group_split_half() {
        let mut document = ProjectDoc::empty("doc", "Doc");
        document.layouts = vec![layout("left", "board"), layout("right", "board")];
        let ids = ["left".to_owned(), "right".to_owned()];

        let summary = LayoutGroupSummaryView::new(&document, "board", &ids);

        assert_eq!(summary.map(|s| s.heading), Some("Split half".to_owned()));
    }

    #[test]
    fn group_summary_projects_partner_name_for_canonical_same_board_pair() {
        use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair};
        use boardstudio_model::model::{Board, Matrix, Pose2, Vec2};

        let mut document = ProjectDoc::empty("doc", "Doc");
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
        document.matrices.push(Matrix {
            id: "matrix-left".into(),
            name: Some("Left Matrix".into()),
            rows: 1,
            columns: 1,
            pitch: Vec2 { x: 19.0, y: 19.0 },
            origin: Vec2::default(),
            definition_id: "switch".into(),
            part_ids: vec![],
            board_id: Some("board".into()),
            mirror: None,
            rotation: None,
            edge_gap: None,
            diode_direction: None,
            column_layout: vec![],
            row_layout: vec![],
            anchor: None,
            cells: vec![],
        });
        let mut left = layout("left", "board");
        left.matrix_ids = vec!["matrix-left".into()];
        left.part_ids.clear();
        let mut right = layout("right", "board");
        right.matrix_ids.clear();
        right.part_ids.clear();
        let mut free = layout("free", "board");
        free.matrix_ids.clear();
        free.part_ids.clear();
        document.layouts = vec![left, right, free];
        document.mirrored_pairs.push(MirroredPair {
            id: "pair-1".into(),
            source: MirrorDestination::SameBoardLayout("left".into()),
            destination: MirrorDestination::SameBoardLayout("right".into()),
            mapping: Pose2 {
                at: Vec2 { x: 100.0, y: 0.0 },
                rotation: 0.0,
            },
            overrides: vec![],
        });

        let resolved = boardstudio_application::resolved_document(&document);
        let left_summary = LayoutGroupSummaryView::new(&resolved, "board", &["left".into()])
            .expect("left half summary");
        assert_eq!(left_summary.partner_name.as_deref(), Some("Half right"));
        assert_eq!(left_summary.matrices.len(), 1);

        let right_summary = LayoutGroupSummaryView::new(&resolved, "board", &["right".into()])
            .expect("right half summary");
        assert_eq!(right_summary.partner_name.as_deref(), Some("Half left"));
        assert_eq!(right_summary.matrices.len(), 1);

        let free_summary = LayoutGroupSummaryView::new(&resolved, "board", &["free".into()])
            .expect("unpaired summary");
        assert_eq!(free_summary.partner_name, None);
    }
}
