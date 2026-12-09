//! Matrix-context relation queries plus the canvas relation highlight
//! primitives, rendered from the pure `matrix_relations` projection.
use crate::matrix_relations::{MatrixRelations, cross_matrix_note, matrix_relations};
use crate::objects;
use crate::runtime::Runtime;
use crate::selection;
use boardstudio_application::ReadModel;
use boardstudio_web_ui_model::state::{FieldPreview, RelationHighlight};
use dioxus::prelude::*;

pub fn relation_target_request(
    runtime: &Runtime,
    mut req: objects::TreeSelectRequest,
) -> Option<objects::TreeSelectRequest> {
    if runtime.scope().as_ref() != Some(&req.scope) {
        return None;
    }
    let model = runtime.model();
    if let objects::TreeContext::Component {
        part_id: Some(pid), ..
    } = &req.context
    {
        req.context = objects::component_context_for_finding_part(&model, pid)?;
    }
    if !selection::context_is_current(&model, &req.scope, &req.context) {
        return None;
    }
    if let objects::TreeContext::Key {
        matrix_id,
        row,
        column,
    } = &req.context
    {
        let doc = &model.accepted.as_ref()?.document;
        if doc
            .matrices
            .iter()
            .find(|m| m.id == *matrix_id)?
            .cells
            .iter()
            .any(|c| c.row == *row && c.column == *column && c.deleted)
        {
            return None;
        }
    }
    Some(req)
}

pub fn matrix_context_relations(
    model: &ReadModel,
    selected: Option<&objects::ScopedTreeContext>,
) -> Option<MatrixRelations> {
    let selected = selected?;
    if !selection::context_is_current(model, &selected.scope, &selected.context) {
        return None;
    }
    let matrix_id = match &selected.context {
        objects::TreeContext::Matrix { matrix_id }
        | objects::TreeContext::Row { matrix_id, .. }
        | objects::TreeContext::Column { matrix_id, .. }
        | objects::TreeContext::Key { matrix_id, .. }
        | objects::TreeContext::Component {
            matrix_id: Some(matrix_id),
            ..
        } => matrix_id,
        _ => return None,
    };
    let snap = model.accepted.as_ref()?;
    let scene = snap
        .scene
        .matrix_scenes
        .iter()
        .find(|s| s.matrix_id == *matrix_id)?;
    let mut rels = matrix_relations(
        &snap.document,
        scene,
        &selected.context,
        &snap.scene.matrix_scenes,
    )?;
    rels.selection_note = cross_matrix_note(
        &snap.scene.matrix_scenes,
        &selected.context,
        &model.selected_part_ids,
    );
    Some(rels)
}

/// Whether the amber at-rest field preview (ticket 16) currently marks
/// `part_id`. Distinct from the violet dashed Relations reference: the
/// preview names the keys one Inspector number field would move, and it
/// wins ties so the hovered field reads through a reference.
pub fn field_previews(part_id: Option<&String>) -> bool {
    let preview = try_use_context::<FieldPreview>();
    part_id.is_some_and(|id| {
        preview.is_some_and(|target| {
            target.0()
                .as_ref()
                .is_some_and(|state| state.parts.contains(id))
        })
    })
}

#[component]
pub fn RelationMatrixKey(
    part_id: Option<String>,
    selected: bool,
    #[props(default)] dimmed: bool,
    /// Ticket 17: the canvas anchor badge target. The violet dashed reference
    /// stands while the selection does, so it wins over dimming like the
    /// selection itself; the amber field preview still wins every tie.
    #[props(default)]
    anchor_target: bool,
    /// Ticket 02: the pointer rests on this key (prototype variant D). The
    /// caller only sets it while no amber preview marks the key, so the
    /// preview keeps winning every tie.
    #[props(default)]
    hovered: bool,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    transform: String,
    matrix_id: String,
    row: u32,
    column: u32,
    on_pointer_down: EventHandler<PointerEvent>,
) -> Element {
    let RelationHighlight(highlight) = use_context::<RelationHighlight>();
    let highlighted = part_id.as_ref().is_some_and(|id| {
        highlight()
            .as_ref()
            .is_some_and(|part_ids| part_ids.contains(id))
    });
    // Ticket 14: selection stays solid on the dimmed half; only unselected
    // unfocused keys fade to the grey dashed outline. Ticket 16: the amber
    // at-rest field preview wins ties so the hovered field reads through
    // selection, dimming and violet references alike. Ticket 17: the badge
    // target is selection chrome, so it wins over dimming like the selection.
    // Ticket 02: key hover (prototype variant D) tints the key but never
    // overrides the amber preview; the caller only sets `hovered` then.
    let previewed = field_previews(part_id.as_ref());
    let base = if previewed {
        "fill-geometry-fill-muted/55 stroke-warning stroke-[0.42]"
    } else if selected {
        "fill-selected stroke-primary stroke-[0.42]"
    } else if hovered && dimmed {
        "fill-muted-foreground stroke-muted-foreground stroke-[0.42]"
    } else if hovered {
        "fill-selected/60 stroke-primary stroke-[0.42]"
    } else if anchor_target {
        "fill-geometry-fill-muted/55 stroke-geometry-anchor stroke-[0.42] [stroke-dasharray:1.2_0.8]"
    } else if highlighted {
        "fill-geometry-fill-muted/55 stroke-geometry-part stroke-[0.42] [stroke-dasharray:1.2_0.8]"
    } else if dimmed {
        "fill-none stroke-border-strong/55 stroke-[0.3]"
    } else {
        "fill-geometry-fill-muted/55 stroke-geometry-outline stroke-[0.28]"
    };
    let visible_highlight = highlighted && !previewed && !selected;
    let visible_dimmed = dimmed && !selected && !anchor_target && !highlighted && !previewed;
    let visible_anchor = anchor_target && !selected && !previewed;
    rsx! {
        rect {
            class: "pointer-events-none {base}",
            "data-selected": "{selected}",
            "data-relation-highlight": "{visible_highlight}",
            "data-field-preview": "{previewed}",
            "data-dimmed": "{visible_dimmed}",
            "data-anchor-target": "{visible_anchor}",
            "data-hovered": "{hovered}",
            x: "{x}", y: "{y}", width: "{width}", height: "{height}", rx: "0.9",
            transform: "{transform}", "data-matrix-id": "{matrix_id}", "data-row": "{row}", "data-column": "{column}",
            onpointerdown: move |event| on_pointer_down.call(event)
        }
    }
}

#[component]
pub fn RelationPartOutline(
    part_id: String,
    selected: bool,
    points: String,
    #[props(default)] dimmed: bool,
    /// Ticket 17: the canvas anchor badge target, like the key rect above.
    #[props(default)]
    anchor_target: bool,
    /// Ticket 02: the pointer rests on this part (prototype variant D). The
    /// caller only sets it while no amber preview marks the part, so the
    /// preview keeps winning every tie.
    #[props(default)]
    hovered: bool,
) -> Element {
    let RelationHighlight(highlight) = use_context::<RelationHighlight>();
    let highlighted = highlight()
        .as_ref()
        .is_some_and(|part_ids| part_ids.contains(&part_id));
    let previewed = field_previews(Some(&part_id));
    let base = if previewed {
        "fill-geometry-body stroke-warning stroke-[0.8]"
    } else if selected {
        "fill-selected stroke-primary stroke-[0.8]"
    } else if hovered && dimmed {
        "fill-muted-foreground stroke-muted-foreground stroke-[0.8]"
    } else if hovered {
        "fill-selected/60 stroke-primary stroke-[0.8]"
    } else if anchor_target {
        "fill-geometry-body stroke-geometry-anchor stroke-[0.8] [stroke-dasharray:1.2_0.8]"
    } else if highlighted {
        "fill-geometry-body stroke-geometry-part stroke-[0.8] [stroke-dasharray:1.2_0.8]"
    } else if dimmed {
        "fill-none stroke-border-strong/55 stroke-[0.4]"
    } else {
        "fill-geometry-body stroke-geometry-part stroke-[0.4]"
    };
    let visible_highlight = highlighted && !previewed && !selected;
    let visible_dimmed = dimmed && !selected && !anchor_target && !highlighted && !previewed;
    let visible_anchor = anchor_target && !selected && !previewed;
    rsx! {
        polygon {
            points: "{points}",
            class: "cursor-grab {base}",
            "data-geometry": "part-outline",
            "data-selected": "{selected}",
            "data-relation-highlight": "{visible_highlight}",
            "data-field-preview": "{previewed}",
            "data-dimmed": "{visible_dimmed}",
            "data-anchor-target": "{visible_anchor}",
            "data-hovered": "{hovered}",
        }
    }
}
