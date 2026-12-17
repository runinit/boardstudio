use super::*;

#[derive(Clone, PartialEq)]
struct ConstraintDraft {
    kind: ConstraintKind,
    source_part_id: String,
    offset_axes: OffsetAxes,
    offset_x: String,
    offset_y: String,
    rotation: String,
    mirror_line_x: String,
    mirror_line_y: String,
    mirror_line_angle: String,
}

impl ConstraintDraft {
    fn from_accepted(
        constraint: Option<&Constraint>,
        source_part_id: String,
        offset_axes: OffsetAxes,
        offset_x: String,
        offset_y: String,
        rotation: String,
    ) -> Self {
        let kind = match constraint {
            Some(Constraint::Framed {
                relation: ConstraintRelation::MirrorLine { .. },
                ..
            }) => ConstraintKind::MirrorLine,
            _ => ConstraintKind::Offset,
        };
        let (mirror_line_x, mirror_line_y, mirror_line_angle) = match constraint {
            Some(Constraint::Framed {
                relation: ConstraintRelation::MirrorLine { at, angle },
                ..
            }) => (at.x.to_string(), at.y.to_string(), angle.to_string()),
            _ => ("0".to_owned(), "0".to_owned(), "90".to_owned()),
        };
        Self {
            kind,
            source_part_id,
            offset_axes,
            offset_x,
            offset_y,
            rotation,
            mirror_line_x,
            mirror_line_y,
            mirror_line_angle,
        }
    }

    fn kind_value(&self) -> &'static str {
        match self.kind {
            ConstraintKind::Offset => "offset",
            ConstraintKind::MirrorLine => "mirror-line",
        }
    }
}

/// Tracks the unsaved constraint form draft for the current selection.
///
/// Excludes `snapshot_token` and `revision` from the reset key so unrelated
/// accepted edits on the same part (position, outline, another part) do not
/// wipe an unsaved constraint draft; only a scope, generation, or selection
/// change, or a change to `active_constraint`, resets the draft.
fn use_constraint_draft(
    relations: &ComponentRelations,
    owner: &LayoutComponentInspectorOwner,
    mut error: Signal<Option<String>>,
) -> Signal<ConstraintDraft> {
    let initial_offset = offset_drafts(
        relations.active_constraint.as_ref(),
        &relations.board_parts,
        &owner.part_id,
    );
    let initial_draft = ConstraintDraft::from_accepted(
        relations.active_constraint.as_ref(),
        initial_offset.source_part_id,
        initial_offset.axes,
        initial_offset.offset_x,
        initial_offset.offset_y,
        initial_offset.rotation,
    );
    let mut draft = use_signal(|| initial_draft);
    let reset_board_parts = relations.board_parts.clone();
    let draft_identity = (
        owner.scope.clone(),
        owner.context_generation,
        owner.part_id.clone(),
        owner.selected_part_ids.clone(),
    );
    let accepted_constraint = (draft_identity, relations.active_constraint.clone());
    use_effect(use_reactive(
        (&accepted_constraint,),
        move |(((_, _, reset_part_id, _), constraint),)| {
            let drafts = offset_drafts(constraint.as_ref(), &reset_board_parts, &reset_part_id);
            draft.set(ConstraintDraft::from_accepted(
                constraint.as_ref(),
                drafts.source_part_id,
                drafts.axes,
                drafts.offset_x,
                drafts.offset_y,
                drafts.rotation,
            ));
            error.set(None);
        },
    ));
    draft
}

pub(super) fn use_constraint_controls(
    relations: &ComponentRelations,
    reference: &str,
    owner: &LayoutComponentInspectorOwner,
    on_action: EventHandler<LayoutComponentInspectorAction>,
    error: Signal<Option<String>>,
) -> Element {
    let part_id = owner.part_id.clone();
    let mut draft = use_constraint_draft(relations, owner, error);
    let has_active_constraint = relations.active_constraint.is_some();
    // A choice on a saved offset converts it at once; a new one only sets the default.
    let mut choose_offset_axes = {
        let action = on_action;
        let saved_offset_id = relations
            .active_constraint
            .as_ref()
            .filter(|constraint| constraint.offset_axes().is_some())
            .map(|constraint| constraint.id().to_owned());
        let owner = owner.clone();
        move |to: OffsetAxes| {
            draft.write().offset_axes = to;
            if let Some(constraint_id) = saved_offset_id.as_ref() {
                action.call(LayoutComponentInspectorAction::ConvertOffsetAxes {
                    owner: owner.clone(),
                    constraint_id: constraint_id.clone(),
                    to,
                });
            }
        }
    };
    let save_constraint = {
        let action = on_action;
        let mut error = error;
        let owner = owner.clone();
        let part_id = part_id.clone();
        move |_| {
            let current = draft.read().clone();
            let owner = owner.clone();
            if current.source_part_id.is_empty() || current.source_part_id == part_id {
                error.set(Some("Choose another part on this board.".to_owned()));
                return;
            }
            let values = match current.kind {
                ConstraintKind::Offset => {
                    let (Ok(x), Ok(y), Ok(rotation)) = (
                        current.offset_x.parse::<f64>(),
                        current.offset_y.parse::<f64>(),
                        current.rotation.parse::<f64>(),
                    ) else {
                        error.set(Some("Enter finite constraint values.".to_owned()));
                        return;
                    };
                    if !x.is_finite() || !y.is_finite() || !rotation.is_finite() {
                        error.set(Some("Enter finite constraint values.".to_owned()));
                        return;
                    }
                    let offset = Vec2 { x, y };
                    offset_values(current.offset_axes, offset, rotation)
                }
                ConstraintKind::MirrorLine => {
                    let (Ok(x), Ok(y), Ok(angle)) = (
                        current.mirror_line_x.parse::<f64>(),
                        current.mirror_line_y.parse::<f64>(),
                        current.mirror_line_angle.parse::<f64>(),
                    ) else {
                        error.set(Some("Enter finite mirror line values.".to_owned()));
                        return;
                    };
                    if !x.is_finite() || !y.is_finite() || !angle.is_finite() {
                        error.set(Some("Enter finite mirror line values.".to_owned()));
                        return;
                    }
                    LayoutConstraintValues::Framed {
                        relation: ConstraintRelation::MirrorLine {
                            at: Vec2 { x, y },
                            angle,
                        },
                    }
                }
            };
            error.set(None);
            action.call(LayoutComponentInspectorAction::SetConstraint {
                owner: owner.clone(),
                source_part_id: current.source_part_id,
                values: values.framed(),
            });
        }
    };
    let active_constraint_id = relations
        .active_constraint
        .as_ref()
        .map(|constraint| constraint.id().to_owned());
    let remove_constraint = {
        let action = on_action;
        let owner = owner.clone();
        move |_| {
            if let Some(constraint_id) = active_constraint_id.as_ref() {
                action.call(LayoutComponentInspectorAction::RemoveConstraint {
                    owner: owner.clone(),
                    constraint_id: constraint_id.clone(),
                });
            }
        }
    };
    let active_constraint = relations.active_constraint.clone();
    let board_parts = relations.board_parts.clone();
    let constraint_source_reference = active_constraint
        .as_ref()
        .and_then(|constraint| {
            board_parts
                .iter()
                .find(|part| part.id == constraint.source())
                .map(|part| part.reference.clone())
                .or_else(|| Some(constraint.source().to_owned()))
        })
        .unwrap_or_else(|| "A part".to_owned());
    let constraint_target_reference = active_constraint
        .as_ref()
        .and_then(|constraint| {
            board_parts
                .iter()
                .find(|part| part.id == constraint.target())
                .map(|part| part.reference.clone())
                .or_else(|| Some(constraint.target().to_owned()))
        })
        .unwrap_or_else(|| reference.to_owned());
    let current = draft.read().clone();

    rsx! {
        PanelAccordion {
            title: "Layout constraint".to_owned(),
            badge: if active_constraint.is_some() { "Active" } else { "Optional" },
            badge_tone: if active_constraint.is_some() { StatusBadgeTone::Ready } else { StatusBadgeTone::Neutral },
            default_open: active_constraint.is_some(),
                if board_parts.iter().filter(|part| part.id != part_id).count() > 0 {
                    SelectField::<String> {
                        id: "layout-constraint-type",
                        label: "Constraint type",
                        aria_label: "Constraint type",
                        value: current.kind_value().to_owned(),
                        options: vec![
                            ("offset".into(), "Offset from part".into()),
                            ("mirror-line".into(), "Mirror line".into()),
                        ],
                        on_commit: move |choice: String| {
                            draft.write().kind = match choice.as_str() {
                                "mirror-line" => ConstraintKind::MirrorLine,
                                _ => ConstraintKind::Offset,
                            };
                        },
                    }
                    {
                        let mut source_options: Vec<(String, String)> = Vec::new();
                        if !board_parts.iter().any(|part| part.id == current.source_part_id) {
                            source_options
                                .push((
                                    current.source_part_id.clone(),
                                    constraint_source_reference.to_string(),
                                ));
                        }
                        for part in board_parts.iter().filter(|part| part.id != part_id) {
                            source_options
                                .push((part.id.to_string(), part.reference.to_string()));
                        }
                        let board_parts = board_parts.clone();
                        rsx! {
                            SelectField::<String> {
                                id: "layout-constraint-source",
                                label: "Source part",
                                aria_label: "Constraint source part",
                                value: current.source_part_id.clone(),
                                options: source_options,
                                on_commit: move |choice: String| {
                                    let mut guard = draft.write();
                                    if !has_active_constraint {
                                        guard.offset_axes = default_axes_for_source(&board_parts, &choice);
                                    }
                                    guard.source_part_id = choice;
                                },
                            }
                        }
                    }
                    if current.kind == ConstraintKind::Offset {
                        SelectField::<String> {
                            id: "layout-constraint-offset-axes",
                            label: "Offset axes",
                            aria_label: "Offset axes",
                            value: offset_axes_value(current.offset_axes).to_owned(),
                            options: vec![
                                (offset_axes_value(OffsetAxes::Board).to_owned(), "Offset on board axes".into()),
                                (offset_axes_value(OffsetAxes::Part).to_owned(), "Offset along part axes".into()),
                            ],
                            on_commit: move |choice: String| choose_offset_axes(offset_axes_from_value(&choice)),
                        }
                        div { class: "od-field-row",
                            NumericField {
                                id: "layout-constraint-offset-x",
                                label: "Offset X (mm)",
                                aria_label: "Offset X (mm)",
                                value: current.offset_x.parse::<f64>().unwrap_or_default(),
                                on_commit: move |value: f64| draft.write().offset_x = value.to_string(),
                            }
                            NumericField {
                                id: "layout-constraint-offset-y",
                                label: "Offset Y (mm)",
                                aria_label: "Offset Y (mm)",
                                value: current.offset_y.parse::<f64>().unwrap_or_default(),
                                on_commit: move |value: f64| draft.write().offset_y = value.to_string(),
                            }
                        }
                        NumericField {
                            id: "layout-constraint-rotation",
                            label: "Rotation (degrees)",
                            aria_label: "Rotation (degrees)",
                            value: current.rotation.parse::<f64>().unwrap_or_default(),
                            on_commit: move |value: f64| draft.write().rotation = value.to_string(),
                        }
                    } else {
                        div { class: "od-field-row",
                            NumericField {
                                id: "layout-constraint-line-x",
                                label: "Line anchor X (mm)",
                                aria_label: "Mirror line anchor X (mm)",
                                value: current.mirror_line_x.parse::<f64>().unwrap_or_default(),
                                on_commit: move |value: f64| draft.write().mirror_line_x = value.to_string(),
                            }
                            NumericField {
                                id: "layout-constraint-line-y",
                                label: "Line anchor Y (mm)",
                                aria_label: "Mirror line anchor Y (mm)",
                                value: current.mirror_line_y.parse::<f64>().unwrap_or_default(),
                                on_commit: move |value: f64| draft.write().mirror_line_y = value.to_string(),
                            }
                        }
                        NumericField {
                            id: "layout-constraint-line-angle",
                            label: "Line angle (degrees)",
                            aria_label: "Mirror line angle (degrees)",
                            value: current.mirror_line_angle.parse::<f64>().unwrap_or_default(),
                            on_commit: move |value: f64| draft.write().mirror_line_angle = value.to_string(),
                        }
                        p { class: "od-hint m-0", "Footprint geometry stays unchanged. Use a handed definition where needed." }
                    }
                    if active_constraint.is_some() {
                        p { class: "od-hint m-0",
                            "{constraint_source_reference} drives {constraint_target_reference}."
                        }
                    }
                    div { class: "flex flex-wrap gap-1.5",
                        Button {
                            variant: ButtonVariant::Secondary,
                            onclick: save_constraint,
                            if active_constraint.is_some() {
                                "Save constraint"
                            } else {
                                "Add constraint"
                            }
                        }
                        if active_constraint.is_some() {
                            Button {
                                variant: ButtonVariant::Secondary,
                                onclick: remove_constraint,
                                "Remove"
                            }
                        }
                    }
                } else {
                    p { class: "od-hint m-0", "Add another part on this board to create a layout constraint." }
                }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component_offset::BoardPartChoice;
    use boardstudio_application::{SessionEpoch, SnapshotToken};
    use boardstudio_model::model::ConstraintEndpoint;
    use std::{
        cell::Cell,
        future::Future,
        rc::Rc,
        task::{Context, Waker},
    };

    type DraftProbe = Rc<
        Cell<
            Option<(
                Signal<LayoutComponentInspectorOwner>,
                Signal<ComponentRelations>,
                Signal<Option<String>>,
                Signal<ConstraintDraft>,
            )>,
        >,
    >;

    fn host() -> Element {
        let probe = use_context::<DraftProbe>();
        let owner = use_signal(|| LayoutComponentInspectorOwner {
            scope: Scope {
                session_epoch: SessionEpoch(1),
                scope_epoch: 0,
                document_id: "doc".into(),
                board_id: "board".into(),
                instance_id: None,
            },
            snapshot_token: SnapshotToken(1),
            revision: 1,
            context_generation: 1,
            part_id: "p1".into(),
            selected_part_ids: vec!["p1".into()],
        });
        let relations = use_signal(|| ComponentRelations {
            board_parts: vec![
                BoardPartChoice {
                    id: "p1".into(),
                    reference: "U1".into(),
                    matrix_key: false,
                },
                BoardPartChoice {
                    id: "p2".into(),
                    reference: "U2".into(),
                    matrix_key: false,
                },
            ],
            active_constraint: None,
            relationship_summary: String::new(),
            mirrored_half: None,
        });
        let error = use_signal(|| None::<String>);
        let draft = use_constraint_draft(&relations(), &owner(), error);
        let _ = error();
        probe.set(Some((owner, relations, error, draft)));
        rsx! {}
    }

    fn flush(dom: &mut VirtualDom) {
        for _ in 0..8 {
            let work = {
                let mut pending = std::pin::pin!(dom.wait_for_work());
                pending
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
            };
            if work.is_pending() {
                return;
            }
            dom.render_immediate_to_vec();
        }
        panic!("constraint draft host did not settle");
    }

    #[test]
    fn unsaved_constraint_draft_survives_unrelated_accepted_commit_and_resets_on_selection_or_constraint_change()
     {
        let probe = DraftProbe::default();
        let mut dom = VirtualDom::new(host);
        dom.provide_root_context(probe.clone());
        dom.rebuild_in_place();
        flush(&mut dom);

        let (mut owner, mut relations, mut error, mut draft) = probe.get().unwrap();
        draft.write().offset_x = "42".into();
        error.set(Some("dirty".into()));
        flush(&mut dom);

        // Unrelated accepted commit advances token and revision without
        // changing the owner identity or active constraint.
        {
            let mut next = owner.write();
            next.snapshot_token = SnapshotToken(2);
            next.revision = 2;
        }
        flush(&mut dom);
        assert_eq!(draft.read().offset_x, "42");
        assert_eq!(error.read().as_deref(), Some("dirty"));

        // Selecting another part resets the unsaved draft and error.
        {
            let mut next = owner.write();
            next.part_id = "p2".into();
            next.selected_part_ids = vec!["p2".into()];
        }
        flush(&mut dom);
        assert_eq!(draft.read().offset_x, "0");
        assert_eq!(draft.read().source_part_id, "p1");
        assert!(error.read().is_none());

        // Changing the active constraint on the same part syncs to the accepted values.
        draft.write().offset_x = "99".into();
        relations.write().active_constraint = Some(Constraint::Framed {
            id: "c1".into(),
            source: ConstraintEndpoint::Part {
                part_id: "p1".into(),
            },
            target: ConstraintEndpoint::Part {
                part_id: "p2".into(),
            },
            relation: ConstraintRelation::Offset {
                offset: Vec2 { x: 12.5, y: -3.0 },
                rotation: 0.0,
            },
        });
        flush(&mut dom);
        assert_eq!(draft.read().offset_x, "12.5");
        assert_eq!(draft.read().offset_y, "-3");
    }
}
