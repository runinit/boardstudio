use super::*;

#[derive(Clone, PartialEq)]
struct ConstraintDraft {
    kind: ConstraintKind,
    source_part_id: String,
    offset_axes: OffsetAxes,
    offset_x: String,
    offset_y: String,
    rotation: String,
    mirror_axis: MirrorAxis,
    mirror_coordinate: String,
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
            Some(Constraint::Mirror { .. }) => ConstraintKind::Mirror,
            Some(Constraint::Framed {
                relation: ConstraintRelation::MirrorLine { .. },
                ..
            }) => ConstraintKind::MirrorLine,
            _ => ConstraintKind::Offset,
        };
        let (mirror_axis, mirror_coordinate, mirror_line_x, mirror_line_y, mirror_line_angle) =
            match constraint {
                Some(Constraint::Mirror {
                    axis, coordinate, ..
                }) => (
                    axis.clone(),
                    coordinate.to_string(),
                    "0".to_owned(),
                    "0".to_owned(),
                    "90".to_owned(),
                ),
                Some(Constraint::Framed {
                    relation: ConstraintRelation::MirrorLine { at, angle },
                    ..
                }) => (
                    MirrorAxis::Vertical,
                    "0".to_owned(),
                    at.x.to_string(),
                    at.y.to_string(),
                    angle.to_string(),
                ),
                _ => (
                    MirrorAxis::Vertical,
                    "0".to_owned(),
                    "0".to_owned(),
                    "0".to_owned(),
                    "90".to_owned(),
                ),
            };
        Self {
            kind,
            source_part_id,
            offset_axes,
            offset_x,
            offset_y,
            rotation,
            mirror_axis,
            mirror_coordinate,
            mirror_line_x,
            mirror_line_y,
            mirror_line_angle,
        }
    }

    fn kind_value(&self) -> &'static str {
        match self.kind {
            ConstraintKind::Offset => "offset",
            ConstraintKind::Mirror => "mirror",
            ConstraintKind::MirrorLine => "mirror-line",
        }
    }

    fn mirror_axis_value(&self) -> &'static str {
        if self.mirror_axis == MirrorAxis::Vertical {
            "vertical"
        } else {
            "horizontal"
        }
    }
}

pub(super) fn use_constraint_controls(
    relations: &ComponentRelations,
    reference: &str,
    identity: &ComponentInspectorDraftOwner,
    owner: LayoutComponentInspectorOwner,
    on_action: EventHandler<LayoutComponentInspectorAction>,
    mut error: Signal<Option<String>>,
) -> Element {
    let part_id = owner.part_id.clone();
    let initial_offset = offset_drafts(
        relations.active_constraint.as_ref(),
        &relations.board_parts,
        &part_id,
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
    let reset_part_id = part_id.clone();
    let reset_board_parts = relations.board_parts.clone();
    let accepted_constraint = (identity.clone(), relations.active_constraint.clone());
    use_effect(use_reactive(
        (&accepted_constraint,),
        move |((_, constraint),)| {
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
        let retain_legacy_form = relations
            .active_constraint
            .as_ref()
            .is_some_and(|constraint| !matches!(constraint, Constraint::Framed { .. }));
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
                    if retain_legacy_form {
                        offset_values(current.offset_axes, offset, rotation)
                    } else {
                        LayoutConstraintValues::Framed {
                            relation: match current.offset_axes {
                                OffsetAxes::Board => {
                                    ConstraintRelation::Offset { offset, rotation }
                                }
                                OffsetAxes::Part => {
                                    ConstraintRelation::PartOffset { offset, rotation }
                                }
                            },
                        }
                    }
                }
                ConstraintKind::Mirror => {
                    let Ok(coordinate) = current.mirror_coordinate.parse::<f64>() else {
                        error.set(Some("Enter a finite axis coordinate.".to_owned()));
                        return;
                    };
                    if !coordinate.is_finite() {
                        error.set(Some("Enter a finite axis coordinate.".to_owned()));
                        return;
                    }
                    if retain_legacy_form {
                        LayoutConstraintValues::Mirror {
                            axis: current.mirror_axis,
                            coordinate,
                        }
                    } else {
                        let axis = current.mirror_axis;
                        let at = match axis {
                            MirrorAxis::Vertical => Vec2 {
                                x: coordinate,
                                y: 0.0,
                            },
                            MirrorAxis::Horizontal => Vec2 {
                                x: 0.0,
                                y: coordinate,
                            },
                        };
                        LayoutConstraintValues::Framed {
                            relation: ConstraintRelation::MirrorLine {
                                at,
                                angle: if axis == MirrorAxis::Vertical {
                                    90.0
                                } else {
                                    0.0
                                },
                            },
                        }
                    }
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
                values,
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
                            ("mirror".into(), "Mirror placement across axis".into()),
                            ("mirror-line".into(), "Mirror line".into()),
                        ],
                        on_commit: move |choice: String| {
                            draft.write().kind = match choice.as_str() {
                                "mirror" => ConstraintKind::Mirror,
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
                    } else if current.kind == ConstraintKind::Mirror {
                        SelectField::<String> {
                            id: "layout-constraint-mirror-axis",
                            label: "Axis",
                            aria_label: "Mirror axis",
                            value: current.mirror_axis_value().to_owned(),
                            options: vec![
                                ("vertical".into(), "Vertical".into()),
                                ("horizontal".into(), "Horizontal".into()),
                            ],
                            on_commit: move |choice: String| {
                                draft.write().mirror_axis = if choice == "horizontal" {
                                    MirrorAxis::Horizontal
                                } else {
                                    MirrorAxis::Vertical
                                };
                            },
                        }
                        NumericField {
                            id: "layout-constraint-axis-coordinate",
                            label: "Axis coordinate (mm)",
                            aria_label: "Axis coordinate (mm)",
                            value: current.mirror_coordinate.parse::<f64>().unwrap_or_default(),
                            on_commit: move |value: f64| draft.write().mirror_coordinate = value.to_string(),
                        }
                        p { class: "od-hint m-0", "Footprint geometry stays unchanged. Use a handed definition where needed." }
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
                            button_type: "button",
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
                                button_type: "button",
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
